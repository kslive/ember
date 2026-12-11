//! Shared harness: lab dirs, the synthetic fixture (written by the app's own `MeetingStore`),
//! an optional copy of a real database, the defaults switch and a JSON-RPC stdio client
//! driving the real `ember-mcp` binary.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, UNIX_EPOCH};

use ember_core::{Meeting, MeetingSummary, TranscriptSegment, TranscriptSource};
use ember_store::MeetingStore;
use serde_json::{Value, json};

/// A real database to copy (never opened in place): `EMBER_MCP_TEST_DB`, else the lab backup.
pub fn real_db_source() -> Option<PathBuf> {
    let p = std::env::var_os("EMBER_MCP_TEST_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/Users/kslff/ember-rs-lab/Orchestrator/backup-1713/AppSupport/ember.sqlite"));
    p.is_file().then_some(p)
}

/// A scratch directory, removed when dropped (DB copies are ~15 MB each).
pub struct Lab(PathBuf);

impl std::ops::Deref for Lab {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn lab(name: &str) -> Lab {
    let d = std::env::temp_dir().join(format!("ember-mcp-tests-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Lab(d)
}

/// Copies the real database into `dir` (falls back to the fixture when none is available).
pub fn real_or_fixture(dir: &Path) -> (PathBuf, bool) {
    let db = dir.join("ember.sqlite");
    match real_db_source() {
        Some(src) => {
            std::fs::copy(src, &db).unwrap();
            (db, true)
        }
        None => (fixture(dir), false),
    }
}

/// 2026-11-03 10:00 / 2026-11-20 15:30 / 2026-12-01 09:00 Moscow time (UTC+3, no DST).
pub const T1: f64 = 1_793_689_200.0;
pub const T2: f64 = 1_795_177_800.0;
pub const T3: f64 = 1_796_104_800.0;
pub const ID1: &str = "AAAAAAAA-1111-4000-8000-000000000001";
pub const ID2: &str = "AAAAAAAA-2222-4000-8000-000000000002";
pub const ID3: &str = "BBBBBBBB-3333-4000-8000-000000000003";

fn seg(meeting: &str, i: usize, text: &str, start: f64, source: TranscriptSource) -> TranscriptSegment {
    TranscriptSegment {
        id: format!("{meeting}-{i}"),
        meeting_id: meeting.into(),
        text: text.into(),
        start_seconds: start,
        end_seconds: start + 4.0,
        source,
    }
}

fn meeting(id: &str, title: &str, at: f64, dur: f64) -> Meeting {
    let t = UNIX_EPOCH + Duration::from_secs_f64(at);
    Meeting {
        id: id.into(),
        title: title.into(),
        created_at: t,
        updated_at: t,
        duration_seconds: Some(dur),
        participant_count: None,
        folder_path: None,
        template_id: "standard".into(),
    }
}

/// Three meetings written through the app's own store code (same DDL, migrations, encodings).
pub fn fixture(dir: &Path) -> PathBuf {
    let db = dir.join("ember.sqlite");
    let mut s = MeetingStore::open_at(&db);
    assert!(!s.persistence_degraded());
    s.upsert(&meeting(ID1, "Планирование бюджета", T1, 1800.0));
    s.save_transcript(
        ID1,
        &[
            seg(ID1, 0, "Привет, начнём с бюджета на квартал.", 5.0, TranscriptSource::Mic),
            seg(ID1, 1, "Маркетинг просит два миллиона, ещё ёлка для офиса.", 65.0, TranscriptSource::System),
            seg(ID1, 2, "Предлагаю урезать до полутора миллионов.", 125.0, TranscriptSource::Mic),
            seg(ID1, 3, "Тогда наймём двух инженеров к пятнадцатому марта.", 185.0, TranscriptSource::System),
            seg(ID1, 4, "Договорились, бюджет утверждён.", 1790.0, TranscriptSource::Mic),
        ],
    );
    s.save_summary(
        ID1,
        &MeetingSummary {
            tldr: String::new(),
            decisions: vec![],
            tasks: vec![],
            markdown: "# Бюджет на квартал\n\n> [!tip]\n> Урезали маркетинг до полутора миллионов и наняли двух инженеров.\n\n## Решения\n\n- Бюджет маркетинга — полтора миллиона.\n- Найм двух инженеров к 15 марта.".into(),
            edited_at: None,
        },
    );
    s.upsert(&meeting(ID2, "Daily standup", T2, 600.0));
    s.save_transcript(
        ID2,
        &[
            seg(ID2, 0, "Yesterday I finished the MCP server.", 2.0, TranscriptSource::Mic),
            seg(ID2, 1, "Great, any blockers with the budget?", 8.0, TranscriptSource::System),
        ],
    );
    s.upsert(&meeting(ID3, "Интервью с кандидатом", T3, 3600.0));
    let long: Vec<TranscriptSegment> = (0..1200)
        .map(|i| {
            let src = if i % 2 == 0 { TranscriptSource::Mic } else { TranscriptSource::System };
            seg(ID3, i, &format!("Реплика номер {i}: рассказываю про опыт работы и проекты."), i as f64 * 3.0, src)
        })
        .collect();
    s.save_transcript(ID3, &long);
    drop(s);
    db
}

/// Agent-access switch in an isolated defaults suite (never the app's real domains).
pub struct Access {
    pub suite: String,
}

impl Access {
    /// One suite per test name (stable across runs, so nothing accumulates).
    pub fn new(name: &str) -> Access {
        Access { suite: format!("com.kslff.ember.rs.EmberMCP-tests.{name}") }
    }

    pub fn set(&self, on: bool) {
        let d = ember_platform::prefs::Defaults::suite(&self.suite).expect("suite");
        d.set_bool(ember_core::settings::keys::AGENT_ACCESS, on);
        d.synchronize();
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        if let Some(d) = ember_platform::prefs::Defaults::suite(&self.suite) {
            d.remove(ember_core::settings::keys::AGENT_ACCESS);
            d.synchronize();
        }
        let _ = Command::new("defaults").args(["delete", &self.suite]).stderr(Stdio::null()).status();
        if let Some(home) = std::env::var_os("HOME") {
            let _ = std::fs::remove_file(PathBuf::from(home).join(format!("Library/Preferences/{}.plist", self.suite)));
        }
    }
}

pub struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
    /// Every line sent / received, for session transcripts.
    pub log: Vec<(bool, String)>,
}

impl Client {
    pub fn spawn(db: &Path, access: &Access) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ember-mcp"))
            .arg("--db")
            .arg(db)
            .env("EMBER_DEFAULTS_SUITE", &access.suite)
            .env("TZ", "Europe/Moscow")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn ember-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Client { child, stdin, stdout, next_id: 1, log: Vec::new() }
    }

    pub fn send_line(&mut self, line: &str) {
        self.log.push((true, line.to_string()));
        self.stdin.write_all(line.as_bytes()).unwrap();
        self.stdin.write_all(b"\n").unwrap();
        self.stdin.flush().unwrap();
    }

    pub fn recv(&mut self) -> Value {
        let mut l = String::new();
        let n = self.stdout.read_line(&mut l).unwrap();
        assert!(n > 0, "ember-mcp closed stdout");
        assert!(l.ends_with('\n') && !l.trim_end().contains('\n'));
        self.log.push((false, l.trim_end().to_string()));
        serde_json::from_str(&l).expect("stdout line is JSON")
    }

    /// Raw line → its response.
    pub fn raw(&mut self, line: &str) -> Value {
        self.send_line(line);
        self.recv()
    }

    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let r = self.raw(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string());
        assert_eq!(r["id"], json!(id), "response id");
        assert_eq!(r["jsonrpc"], "2.0");
        r
    }

    pub fn notify(&mut self, method: &str) {
        self.send_line(&json!({"jsonrpc": "2.0", "method": method}).to_string());
    }

    pub fn initialize(&mut self) -> Value {
        let r = self.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "ember-mcp-tests", "version": "1"}}),
        );
        self.notify("notifications/initialized");
        r
    }

    /// `tools/call` → result object (asserts it is not a JSON-RPC error).
    pub fn call(&mut self, tool: &str, args: Value) -> Value {
        let r = self.request("tools/call", json!({"name": tool, "arguments": args}));
        assert!(r.get("error").is_none(), "unexpected JSON-RPC error: {r}");
        r["result"].clone()
    }

    /// A successful call's text.
    pub fn text(&mut self, tool: &str, args: Value) -> String {
        let r = self.call(tool, args.clone());
        assert_eq!(r["isError"], false, "{tool} {args} failed: {r}");
        r["content"][0]["text"].as_str().unwrap().to_string()
    }

    /// A successful call's JSON payload (the text block parsed; equals structuredContent).
    pub fn json(&mut self, tool: &str, args: Value) -> Value {
        let r = self.call(tool, args.clone());
        assert_eq!(r["isError"], false, "{tool} {args} failed: {r}");
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(v, r["structuredContent"]);
        v
    }

    /// Closes stdin and waits: the server must exit cleanly on EOF.
    pub fn close(mut self) -> std::process::ExitStatus {
        drop(self.stdin);
        self.child.wait().unwrap()
    }
}

pub fn file_digest(p: &Path) -> (u64, Vec<u8>, std::time::SystemTime) {
    let bytes = std::fs::read(p).unwrap();
    let meta = std::fs::metadata(p).unwrap();
    (meta.len(), bytes, meta.modified().unwrap())
}

pub fn dir_listing(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

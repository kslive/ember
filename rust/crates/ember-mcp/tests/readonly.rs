//! The server never writes the database and never blocks the app's writes.
//!
//! Ember's store (GRDB defaults ported in `ember_store::MeetingStore`) uses a rollback journal
//! and busy timeout 0: a reader holding a SHARED lock makes the app's COMMIT fail at once, and
//! the app swallows that error. `plain_reader_lock_would_break_app_writes` shows the hazard;
//! `concurrent_app_writes_never_fail_and_reads_stay_consistent` proves ember-mcp avoids it.

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, UNIX_EPOCH};

use common::*;
use ember_core::{Meeting, TranscriptSegment, TranscriptSource};
use ember_store::MeetingStore;
use serde_json::json;

#[test]
fn database_is_byte_for_byte_unchanged() {
    let dir = lab("readonly");
    let (db, _) = real_or_fixture(&dir);
    let before = file_digest(&db);
    let listing = dir_listing(&dir);
    let access = Access::new("readonly");
    access.set(true);
    let mut c = Client::spawn(&db, &access);
    c.initialize();
    let l = c.json("list_meetings", json!({"limit": 200}));
    for m in l["meetings"].as_array().unwrap().iter().take(25) {
        let id = m["id"].as_str().unwrap();
        c.json("get_meeting", json!({"id": id}));
        c.text("get_transcript", json!({"id": id, "limit": 5000}));
    }
    for q in ["бюджет", "MCP", "задача срок", "\"давай\""] {
        c.json("search_meetings", json!({"query": q, "limit": 100}));
    }
    c.json("meeting_stats", json!({}));
    assert!(c.close().success());
    let after = file_digest(&db);
    assert_eq!(before.0, after.0, "size");
    assert!(before.1 == after.1, "content changed");
    assert_eq!(before.2, after.2, "mtime");
    assert_eq!(listing, dir_listing(&dir), "no -journal / -wal / -shm or other files created");
}

#[test]
fn plain_reader_lock_would_break_app_writes() {
    let dir = lab("hazard");
    let db = fixture(&dir);
    let mut app = MeetingStore::open_at(&db);
    let reader = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    reader.execute_batch("BEGIN; SELECT COUNT(*) FROM segment;").unwrap();
    app.rename(ID1, "lost write");
    assert_ne!(app.meeting(ID1).unwrap().title, "lost write", "a SHARED lock makes the app's commit fail silently");
    reader.execute_batch("COMMIT").unwrap();
    app.rename(ID1, "kept write");
    assert_eq!(app.meeting(ID1).unwrap().title, "kept write");
}

fn generation(meeting: &str, g: usize) -> Vec<TranscriptSegment> {
    (0..g)
        .map(|k| TranscriptSegment {
            id: format!("{meeting}-g{g}-{k}"),
            meeting_id: meeting.into(),
            text: format!("gen {g} line {k}"),
            start_seconds: k as f64,
            end_seconds: k as f64 + 0.5,
            source: if k % 2 == 0 { TranscriptSource::Mic } else { TranscriptSource::System },
        })
        .collect()
}

#[test]
fn concurrent_app_writes_never_fail_and_reads_stay_consistent() {
    let dir = lab("concurrent");
    let (db, _) = real_or_fixture(&dir);
    const W: &str = "CCCCCCCC-0000-4000-8000-00000000000C";
    const ROUNDS: usize = 300;
    {
        let mut app = MeetingStore::open_at(&db);
        let t = UNIX_EPOCH + Duration::from_secs(1_797_000_000);
        app.upsert(&Meeting {
            id: W.into(),
            title: "gen 0".into(),
            created_at: t,
            updated_at: t,
            duration_seconds: Some(60.0),
            participant_count: None,
            folder_path: None,
            template_id: String::new(),
        });
    }
    let access = Access::new("concurrent");
    access.set(true);
    let done = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicUsize::new(0));
    const MIN_READS: usize = 60;
    let start = Arc::new(Barrier::new(2));
    let writer = {
        let (db, done, start, reads) = (db.clone(), done.clone(), start.clone(), reads.clone());
        std::thread::spawn(move || {
            // Exactly the app's code path: busy timeout 0, immediate transactions, errors swallowed.
            let mut app = MeetingStore::open_at(&db);
            start.wait();
            let mut failures = Vec::new();
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            let mut g = 0;
            while (g < ROUNDS || reads.load(Ordering::SeqCst) < MIN_READS) && std::time::Instant::now() < deadline {
                g += 1;
                app.save_transcript(W, &generation(W, g % 40 + 1));
                app.rename(W, &format!("gen {g}"));
                let ok_t = app.transcript(W).len() == g % 40 + 1 && app.transcript(W)[0].text == format!("gen {} line 0", g % 40 + 1);
                let ok_m = app.meeting(W).map(|m| m.title) == Some(format!("gen {g}"));
                if !(ok_t && ok_m) {
                    failures.push(g);
                }
                // ~150 commits/s: far above the app's real cadence (end of recording, summary,
                // rename — a few per minute), so readers must interleave between commits.
                std::thread::sleep(Duration::from_millis(10));
            }
            done.store(true, Ordering::SeqCst);
            (failures, g)
        })
    };
    let mut c = Client::spawn(&db, &access);
    c.initialize();
    start.wait();
    while !done.load(Ordering::SeqCst) {
        let t = c.text("get_transcript", json!({"id": W, "limit": 5000}));
        let lines: Vec<&str> = t.lines().filter(|l| l.starts_with('[')).collect();
        if lines.is_empty() {
            assert!(t.contains("no segments match (0 in the meeting)"), "{t}");
            continue;
        }
        // A snapshot holds exactly one generation, complete: `gen g line 0..g-1`.
        let g: usize = lines[0].split("gen ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert_eq!(lines.len(), g, "torn read: {t}");
        for (k, l) in lines.iter().enumerate() {
            assert!(l.ends_with(&format!("gen {g} line {k}")), "torn read: {t}");
        }
        c.json("list_meetings", json!({"limit": 5}));
        c.json("search_meetings", json!({"query": "gen", "meeting_id": W, "limit": 3}));
        reads.fetch_add(1, Ordering::SeqCst);
    }
    let (failures, rounds) = writer.join().unwrap();
    assert!(failures.is_empty(), "app writes lost while ember-mcp was reading: rounds {failures:?}");
    let n = reads.load(Ordering::SeqCst);
    assert!(n >= MIN_READS, "reader made only {n} rounds");
    eprintln!("{rounds} app write rounds (2 commits each), {n} concurrent reader rounds (×3 tool calls), 0 lost writes, 0 torn reads");
}

#[test]
fn wal_database_is_read_without_writing_it() {
    let dir = lab("wal");
    let db = fixture(&dir);
    {
        let c = rusqlite::Connection::open(&db).unwrap();
        let mode: String = c.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "wal");
    }
    let before = file_digest(&db);
    let access = Access::new("wal");
    access.set(true);
    let mut c = Client::spawn(&db, &access);
    c.initialize();
    assert_eq!(c.json("list_meetings", json!({}))["total"], 3);
    assert!(c.text("get_transcript", json!({"id": ID1})).contains("[Я] Привет"));
    assert!(c.close().success());
    assert!(before.1 == file_digest(&db).1, "WAL database content changed");
}

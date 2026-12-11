//! MeetingStore parity tests (specs/08 §2, §12 "Persistence").

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ember_core::{Meeting, MeetingSummary, SummaryTask, TranscriptSegment, TranscriptSource};
use ember_store::MeetingStore;

/// `.schema` of the real 1.7.1 DB (specs/08 §2.2) as stored in `sqlite_master.sql` (the sqlite3
/// CLI prints `CREATE TABLE IF NOT EXISTS` for quoted table names; the stored text has no
/// `IF NOT EXISTS`).
const EXPECTED_SCHEMA: &[(&str, &str)] = &[
    ("grdb_migrations", "CREATE TABLE grdb_migrations (identifier TEXT NOT NULL PRIMARY KEY)"),
    (
        "meeting",
        r#"CREATE TABLE "meeting" ("id" TEXT PRIMARY KEY, "title" TEXT NOT NULL, "createdAt" DOUBLE NOT NULL, "updatedAt" DOUBLE NOT NULL, "duration" DOUBLE, "participants" INTEGER, "folderPath" TEXT, "templateId" TEXT NOT NULL DEFAULT '')"#,
    ),
    (
        "segment",
        r#"CREATE TABLE "segment" ("id" TEXT PRIMARY KEY, "meetingId" TEXT NOT NULL, "text" TEXT NOT NULL, "startSeconds" DOUBLE NOT NULL, "endSeconds" DOUBLE NOT NULL, "idx" INTEGER NOT NULL, "source" TEXT NOT NULL DEFAULT 'unknown', "speaker" INTEGER NOT NULL DEFAULT 0)"#,
    ),
    ("segment_on_meetingId", r#"CREATE INDEX "segment_on_meetingId" ON "segment"("meetingId")"#),
    (
        "summary",
        r#"CREATE TABLE "summary" ("meetingId" TEXT PRIMARY KEY, "tldr" TEXT NOT NULL, "decisions" TEXT NOT NULL, "tasks" TEXT NOT NULL, "markdown" TEXT NOT NULL, "editedAt" DOUBLE)"#,
    ),
];

const IDS: [&str; 5] = ["v1", "v2-segment-source", "v3-segment-speaker", "v4-summary-editedat", "v5-meeting-template"];

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ember-store-tests-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn schema(s: &MeetingStore) -> Vec<(String, String)> {
    let mut st = s
        .connection()
        .prepare("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

fn t(secs: f64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs_f64(secs)
}

fn meeting(id: &str, title: &str, created: f64) -> Meeting {
    Meeting {
        id: id.into(),
        title: title.into(),
        created_at: t(created),
        updated_at: t(created),
        duration_seconds: Some(61.5),
        participant_count: None,
        folder_path: None,
        template_id: String::new(),
    }
}

fn seg(id: &str, mid: &str, text: &str, src: TranscriptSource) -> TranscriptSegment {
    TranscriptSegment { id: id.into(), meeting_id: mid.into(), text: text.into(), start_seconds: 1.0, end_seconds: 2.5, source: src }
}

#[test]
fn fresh_db_schema_migrations_and_journal() {
    let dir = scratch("fresh");
    let path = dir.join("ember.sqlite");
    let s = MeetingStore::open_at(&path);
    assert!(!s.persistence_degraded());
    let got = schema(&s);
    let want: Vec<(String, String)> = EXPECTED_SCHEMA.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(got, want);
    assert_eq!(s.applied_migrations(), IDS);
    let mode: String = s.connection().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "delete");
    let uv: i64 = s.connection().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(uv, 0);
    let fk: i64 = s.connection().query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
    assert_eq!(fk, 1);
    drop(s);
    // Re-open: migrations are a no-op, no -wal/-shm files.
    let s = MeetingStore::open_at(&path);
    assert_eq!(s.applied_migrations(), IDS);
    assert_eq!(schema(&s), want);
    assert!(!dir.join("ember.sqlite-wal").exists() && !dir.join("ember.sqlite-shm").exists());
}

#[test]
fn partial_db_runs_only_missing_migrations() {
    let dir = scratch("partial");
    let path = dir.join("ember.sqlite");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE grdb_migrations (identifier TEXT NOT NULL PRIMARY KEY)").unwrap();
        for (id, stmts) in &ember_store::meeting_store::MIGRATIONS[..3] {
            for s in *stmts {
                c.execute_batch(s).unwrap();
            }
            c.execute("INSERT INTO grdb_migrations VALUES (?)", [id]).unwrap();
        }
        c.execute(
            r#"INSERT INTO meeting (id,title,createdAt,updatedAt) VALUES ('A','old',1.0,1.0)"#,
            [],
        )
        .unwrap();
    }
    let s = MeetingStore::open_at(&path);
    assert_eq!(s.applied_migrations(), IDS);
    assert_eq!(s.meetings().len(), 1);
    assert_eq!(s.meetings()[0].template_id, "");
}

#[test]
fn unopenable_path_falls_back_to_degraded_temp() {
    let s = MeetingStore::open_at(std::path::Path::new("/nonexistent-dir/ember.sqlite"));
    assert!(s.persistence_degraded());
    assert!(s.path().unwrap().starts_with(std::env::temp_dir()));
    let mem = MeetingStore::in_memory();
    assert!(!mem.persistence_degraded());
}

#[test]
fn crud_order_and_columns() {
    let mut s = MeetingStore::in_memory();
    s.upsert(&meeting("B", "second", 200.0));
    s.upsert(&meeting("A", "first", 100.0));
    s.upsert(&meeting("C", "third", 300.0));
    let ids: Vec<&str> = s.meetings().iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["C", "B", "A"], "newest first");

    // upsert updates in place.
    let mut m = meeting("A", "first!", 100.0);
    m.participant_count = Some(3);
    s.upsert(&m);
    assert_eq!(s.meeting("A").unwrap().title, "first!");
    assert_eq!(s.meeting("A").unwrap().participant_count, Some(3));
    assert_eq!(s.meetings().len(), 3);

    // rename bumps updatedAt; set template does not.
    let before = SystemTime::now();
    s.rename("B", "renamed");
    let b = s.meeting("B").unwrap();
    assert_eq!(b.title, "renamed");
    assert!(b.updated_at >= before - Duration::from_millis(1));
    s.set_meeting_template("C", "standard");
    let c = s.meeting("C").unwrap();
    assert_eq!(c.template_id, "standard");
    assert_eq!(c.updated_at, t(300.0));

    // transcript: replace + idx order + source mapping.
    s.save_transcript("A", &[seg("s1", "A", "one", TranscriptSource::Mic), seg("s2", "A", "two", TranscriptSource::System)]);
    s.save_transcript("A", &[seg("s3", "A", "three", TranscriptSource::System), seg("s4", "A", "four", TranscriptSource::Unknown)]);
    let tr = s.transcript("A");
    assert_eq!(tr.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["s3", "s4"]);
    assert_eq!(tr[0].source, TranscriptSource::System);
    let (idx, speaker): (i64, i64) = s
        .connection()
        .query_row("SELECT idx, speaker FROM segment WHERE id='s4'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((idx, speaker), (1, 0));
    s.connection().execute("UPDATE segment SET source='weird' WHERE id='s3'", []).unwrap();
    assert_eq!(s.transcript("A")[0].source, TranscriptSource::Unknown);

    // summary: JSON columns written as Swift JSONEncoder does; upsert; editedAt roundtrip.
    assert!(s.summary("A").is_none());
    let sum = MeetingSummary { markdown: "# T\nbody".into(), ..Default::default() };
    s.save_summary("A", &sum);
    let (dec, tasks, edited): (String, String, Option<f64>) = s
        .connection()
        .query_row("SELECT decisions, tasks, editedAt FROM summary WHERE meetingId='A'", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!((dec.as_str(), tasks.as_str(), edited), ("[]", "[]", None));
    let sum2 = MeetingSummary {
        tldr: "tl".into(),
        decisions: vec!["a/b".into()],
        tasks: vec![SummaryTask { id: "T1".into(), text: "do".into(), assignee: None }],
        markdown: "md2".into(),
        edited_at: Some(t(1_765_000_000.25)),
    };
    s.save_summary("A", &sum2);
    let dec: String = s.connection().query_row("SELECT decisions FROM summary WHERE meetingId='A'", [], |r| r.get(0)).unwrap();
    assert_eq!(dec, r#"["a\/b"]"#);
    assert_eq!(s.summary("A").unwrap(), sum2);
    let n: i64 = s.connection().query_row("SELECT COUNT(*) FROM summary", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
    s.connection().execute("UPDATE summary SET tasks='[{\"text\":\"x\"}]' WHERE meetingId='A'", []).unwrap();
    assert!(s.summary("A").unwrap().tasks.is_empty(), "task without id → []");

    // delete removes meeting + segments + summary.
    s.delete("A");
    assert!(s.meeting("A").is_none());
    assert!(s.transcript("A").is_empty());
    assert!(s.summary("A").is_none());
    assert_eq!(s.meetings().len(), 2);
}

#[test]
fn purge_demo_and_on_change() {
    use std::cell::Cell;
    use std::rc::Rc;
    let mut s = MeetingStore::in_memory();
    let calls = Rc::new(Cell::new(0));
    let c2 = calls.clone();
    s.set_on_change(move |_| c2.set(c2.get() + 1));
    s.upsert(&meeting("demo-1", "demo", 1.0));
    s.upsert(&meeting("real", "real", 2.0));
    s.save_transcript("demo-1", &[seg("d", "demo-1", "x", TranscriptSource::Mic)]);
    s.save_summary("demo-1", &MeetingSummary::default());
    s.purge_demo();
    assert_eq!(s.meetings().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["real"]);
    assert!(s.transcript("demo-1").is_empty());
    assert!(s.summary("demo-1").is_none());
    assert_eq!(calls.get(), 3);
}

/// Opt-in: `EMBER_REAL_DB_COPY=/path/to/copy/ember.sqlite` (a COPY in the lab dir, never the
/// installed DB) — opens it, checks no migration runs and the schema text equals a fresh DB's.
#[test]
fn real_db_copy_if_provided() {
    let Ok(p) = std::env::var("EMBER_REAL_DB_COPY") else { return };
    let p = PathBuf::from(p);
    assert!(!p.starts_with(dirs_app_support_ember()), "use a copy, never the installed DB");
    let before = std::fs::read(&p).unwrap();
    let s = MeetingStore::open_at(&p);
    assert!(!s.persistence_degraded());
    assert_eq!(s.applied_migrations(), IDS);
    let fresh = MeetingStore::in_memory();
    assert_eq!(schema(&s), schema(&fresh));
    let counts: (i64, i64, i64) = s
        .connection()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM meeting), (SELECT COUNT(*) FROM segment), (SELECT COUNT(*) FROM summary)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(s.meetings().len() as i64, counts.0);
    let segs: usize = s.meetings().iter().map(|m| s.transcript(&m.id).len()).sum();
    let sums = s.meetings().iter().filter(|m| s.summary(&m.id).is_some()).count();
    println!("REAL_DB_COUNTS meetings={} segments={} summaries={} reachable_segments={segs} reachable_summaries={sums}", counts.0, counts.1, counts.2);
    drop(s);
    assert_eq!(std::fs::read(&p).unwrap(), before, "opening must not modify the file");
}

fn dirs_app_support_ember() -> PathBuf {
    ember_platform::paths::app_support_of(ember_platform::flavor::prod_identity())
}

/// GRDB busy mode = immediate error: a write while another connection holds the lock fails at
/// once (silently dropped, like Swift `try?`) instead of waiting rusqlite's default 5 s.
#[test]
fn locked_db_write_fails_fast() {
    let dir = scratch("locked");
    let path = dir.join("ember.sqlite");
    let mut s = MeetingStore::open_at(&path);
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let start = std::time::Instant::now();
    s.upsert(&meeting("L", "locked", 1.0));
    assert!(start.elapsed() < Duration::from_millis(500), "took {:?}", start.elapsed());
    other.execute_batch("ROLLBACK").unwrap();
    s.reload();
    assert!(s.meeting("L").is_none(), "write dropped while locked");
}

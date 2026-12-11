//! Port of `Services/Persistence/MeetingStore.swift` on rusqlite, byte-compatible with the
//! Ember 1.7.1 GRDB database (specs/08 §2): same DDL text, `grdb_migrations` bookkeeping with one
//! immediate transaction per migration, GRDB `DatabaseQueue` defaults (foreign keys ON, busy mode
//! = immediate error: rusqlite's default 5 s busy timeout is reset to 0; journal mode untouched =
//! DELETE), GRDB's SQL for every query, and every error
//! swallowed like the Swift `try?`.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ember_core::{Meeting, MeetingSummary, TranscriptSegment, TranscriptSource};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};

use crate::swift_json;

/// Registered migrations, in order (MeetingStore.swift:40-89). Each entry is the SQL GRDB's
/// `create(table:)` / `alter(table:)` builders emit.
pub const MIGRATIONS: &[(&str, &[&str])] = &[
    (
        "v1",
        &[
            r#"CREATE TABLE "meeting" ("id" TEXT PRIMARY KEY, "title" TEXT NOT NULL, "createdAt" DOUBLE NOT NULL, "updatedAt" DOUBLE NOT NULL, "duration" DOUBLE, "participants" INTEGER, "folderPath" TEXT)"#,
            r#"CREATE TABLE "segment" ("id" TEXT PRIMARY KEY, "meetingId" TEXT NOT NULL, "text" TEXT NOT NULL, "startSeconds" DOUBLE NOT NULL, "endSeconds" DOUBLE NOT NULL, "idx" INTEGER NOT NULL)"#,
            r#"CREATE INDEX "segment_on_meetingId" ON "segment"("meetingId")"#,
            r#"CREATE TABLE "summary" ("meetingId" TEXT PRIMARY KEY, "tldr" TEXT NOT NULL, "decisions" TEXT NOT NULL, "tasks" TEXT NOT NULL, "markdown" TEXT NOT NULL)"#,
        ],
    ),
    ("v2-segment-source", &[r#"ALTER TABLE "segment" ADD COLUMN "source" TEXT NOT NULL DEFAULT 'unknown'"#]),
    ("v3-segment-speaker", &[r#"ALTER TABLE "segment" ADD COLUMN "speaker" INTEGER NOT NULL DEFAULT 0"#]),
    ("v4-summary-editedat", &[r#"ALTER TABLE "summary" ADD COLUMN "editedAt" DOUBLE"#]),
    ("v5-meeting-template", &[r#"ALTER TABLE "meeting" ADD COLUMN "templateId" TEXT NOT NULL DEFAULT ''"#]),
];

const GRDB_MIGRATIONS_DDL: &str = "CREATE TABLE IF NOT EXISTS grdb_migrations (identifier TEXT NOT NULL PRIMARY KEY)";

fn unix(t: SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn from_unix(s: f64) -> SystemTime {
    if s >= 0.0 { UNIX_EPOCH + Duration::from_secs_f64(s) } else { UNIX_EPOCH - Duration::from_secs_f64(-s) }
}

type OnChange = Box<dyn Fn(&[Meeting])>;

/// SQLite meeting store (`@MainActor final class MeetingStore`). `meetings` mirrors the Swift
/// `@Published` array; register [`MeetingStore::set_on_change`] to observe reloads.
pub struct MeetingStore {
    conn: Connection,
    meetings: Vec<Meeting>,
    persistence_degraded: bool,
    path: Option<PathBuf>,
    on_change: Option<OnChange>,
}

/// GRDB `DatabaseQueue` connection setup (default `Configuration`).
fn configure(conn: &Connection) -> rusqlite::Result<()> {
    // GRDB `busyMode = .immediateError`; rusqlite installs a 5000 ms busy handler by default.
    conn.busy_timeout(std::time::Duration::ZERO)?;
    conn.execute_batch("PRAGMA foreign_keys = ON")?;
    // GRDB validates the file is a database on open (reads the schema).
    conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))?;
    Ok(())
}

fn open_file(path: &Path) -> Option<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    let conn = Connection::open_with_flags(path, flags).ok()?;
    configure(&conn).ok()?;
    Some(conn)
}

impl MeetingStore {
    /// `MeetingStore()`: `<app support>/ember.sqlite` → `$TMPDIR/ember-<UUID>.sqlite` (degraded)
    /// → in-memory (degraded); then `try? migrate()` and `reload()`.
    pub fn new() -> MeetingStore {
        let dir = ember_platform::paths::app_support();
        let _ = std::fs::create_dir_all(&dir);
        Self::open_at(&dir.join("ember.sqlite"))
    }

    /// Same open/fallback chain for an explicit database path (copies of the real DB, tests).
    pub fn open_at(path: &Path) -> MeetingStore {
        if let Some(c) = open_file(path) {
            return Self::finish(c, false, Some(path.to_owned()));
        }
        let tmp = std::env::temp_dir().join(format!("ember-{}.sqlite", uuid::Uuid::new_v4().to_string().to_uppercase()));
        if let Some(c) = open_file(&tmp) {
            return Self::finish(c, true, Some(tmp));
        }
        let c = Connection::open_in_memory().expect("Ember: cannot open any SQLite database");
        let _ = configure(&c);
        Self::finish(c, true, None)
    }

    /// `MeetingStore(inMemory: true)` — not degraded.
    pub fn in_memory() -> MeetingStore {
        let c = Connection::open_in_memory().expect("Ember: cannot open any SQLite database");
        let _ = configure(&c);
        Self::finish(c, false, None)
    }

    fn finish(conn: Connection, degraded: bool, path: Option<PathBuf>) -> MeetingStore {
        let mut s = MeetingStore { conn, meetings: Vec::new(), persistence_degraded: degraded, path, on_change: None };
        let _ = s.migrate();
        s.reload();
        s
    }

    /// True when the on-disk database couldn't be opened (→ `toast.persistenceDegraded`).
    pub fn persistence_degraded(&self) -> bool {
        self.persistence_degraded
    }

    /// Database file in use (`None` = in-memory).
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The published meeting list, newest first.
    pub fn meetings(&self) -> &[Meeting] {
        &self.meetings
    }

    /// Called after every `reload()` with the new list (the `@Published` sink).
    pub fn set_on_change(&mut self, f: impl Fn(&[Meeting]) + 'static) {
        self.on_change = Some(Box::new(f));
    }

    /// Raw connection (dev tools, tests).
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Identifiers recorded in `grdb_migrations` (empty if the table is missing).
    pub fn applied_migrations(&self) -> Vec<String> {
        let Ok(mut st) = self.conn.prepare("SELECT identifier FROM grdb_migrations") else { return Vec::new() };
        st.query_map([], |r| r.get::<_, String>(0)).map(|it| it.flatten().collect()).unwrap_or_default()
    }

    /// GRDB `DatabaseMigrator.migrate`: ensure `grdb_migrations`, then run every registered
    /// migration not yet applied, in order, each in its own immediate transaction with deferred
    /// foreign-key checks. Stops at the first failure.
    fn migrate(&mut self) -> rusqlite::Result<()> {
        self.conn.execute_batch(GRDB_MIGRATIONS_DDL)?;
        let applied = self.applied_migrations();
        for (id, stmts) in MIGRATIONS {
            if applied.iter().any(|a| a == id) {
                continue;
            }
            self.conn.execute_batch("PRAGMA foreign_keys = OFF")?;
            let res = (|| -> rusqlite::Result<()> {
                let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                for sql in *stmts {
                    tx.execute_batch(sql)?;
                }
                tx.execute("INSERT INTO grdb_migrations VALUES (?)", [id])?;
                let violations: i64 =
                    tx.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
                if violations > 0 {
                    return Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
                        Some("foreign key violation".into()),
                    ));
                }
                tx.commit()
            })();
            self.conn.execute_batch("PRAGMA foreign_keys = ON")?;
            res?;
        }
        Ok(())
    }

    /// Row of `SELECT * FROM "meeting"` → [`Meeting`] (also used by read-only readers: ember-mcp).
    pub fn meeting_row(r: &Row) -> rusqlite::Result<Meeting> {
        Ok(Meeting {
            id: r.get("id")?,
            title: r.get("title")?,
            created_at: from_unix(r.get("createdAt")?),
            updated_at: from_unix(r.get("updatedAt")?),
            duration_seconds: r.get("duration")?,
            participant_count: r.get("participants")?,
            folder_path: r.get("folderPath")?,
            template_id: r.get("templateId")?,
        })
    }

    /// Row of `SELECT * FROM "segment"` → [`TranscriptSegment`]; unknown source → `.unknown`.
    pub fn segment_row(r: &Row) -> rusqlite::Result<TranscriptSegment> {
        let source: String = r.get("source")?;
        Ok(TranscriptSegment {
            id: r.get("id")?,
            meeting_id: r.get("meetingId")?,
            text: r.get("text")?,
            start_seconds: r.get("startSeconds")?,
            end_seconds: r.get("endSeconds")?,
            source: TranscriptSource::from_raw(&source).unwrap_or(TranscriptSource::Unknown),
        })
    }

    /// Row of `SELECT * FROM "summary"` → [`MeetingSummary`]; JSON columns that fail to decode
    /// become `[]`.
    pub fn summary_row(r: &Row) -> rusqlite::Result<MeetingSummary> {
        let decisions: String = r.get("decisions")?;
        let tasks: String = r.get("tasks")?;
        let edited: Option<f64> = r.get("editedAt")?;
        Ok(MeetingSummary {
            tldr: r.get("tldr")?,
            decisions: swift_json::decode_strings(&decisions),
            tasks: swift_json::decode_tasks(&tasks),
            markdown: r.get("markdown")?,
            edited_at: edited.map(from_unix),
        })
    }

    /// `SELECT * FROM "meeting" ORDER BY "createdAt" DESC`; any failure → empty list.
    pub fn reload(&mut self) {
        let rows = (|| -> rusqlite::Result<Vec<Meeting>> {
            let mut st = self.conn.prepare(r#"SELECT * FROM "meeting" ORDER BY "createdAt" DESC"#)?;
            st.query_map([], Self::meeting_row)?.collect()
        })();
        self.meetings = rows.unwrap_or_default();
        if let Some(f) = &self.on_change {
            f(&self.meetings);
        }
    }

    /// GRDB `save`: UPDATE all columns by primary key, INSERT when no row changed; then reload.
    pub fn upsert(&mut self, m: &Meeting) {
        let _ = (|| -> rusqlite::Result<()> {
            let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let changed = tx.execute(
                r#"UPDATE "meeting" SET "title"=?, "createdAt"=?, "updatedAt"=?, "duration"=?, "participants"=?, "folderPath"=?, "templateId"=? WHERE "id"=?"#,
                params![m.title, unix(m.created_at), unix(m.updated_at), m.duration_seconds, m.participant_count, m.folder_path, m.template_id, m.id],
            )?;
            if changed == 0 {
                tx.execute(
                    r#"INSERT INTO "meeting" ("id", "title", "createdAt", "updatedAt", "duration", "participants", "folderPath", "templateId") VALUES (?,?,?,?,?,?,?,?)"#,
                    params![m.id, m.title, unix(m.created_at), unix(m.updated_at), m.duration_seconds, m.participant_count, m.folder_path, m.template_id],
                )?;
            }
            tx.commit()
        })();
        self.reload();
    }

    /// `UPDATE meeting SET title = ?, updatedAt = <now> WHERE id = ?`; reload.
    pub fn rename(&mut self, id: &str, title: &str) {
        let _ = self.write(|c| {
            c.execute("UPDATE meeting SET title = ?, updatedAt = ? WHERE id = ?", params![title, unix(SystemTime::now()), id])
                .map(|_| ())
        });
        self.reload();
    }

    /// `UPDATE meeting SET templateId = ? WHERE id = ?` (does not bump updatedAt); reload.
    pub fn set_meeting_template(&mut self, id: &str, template_id: &str) {
        let _ = self.write(|c| c.execute("UPDATE meeting SET templateId = ? WHERE id = ?", params![template_id, id]).map(|_| ()));
        self.reload();
    }

    /// Fetch by primary key.
    pub fn meeting(&self, id: &str) -> Option<Meeting> {
        self.conn
            .query_row(r#"SELECT * FROM "meeting" WHERE "id" = ?"#, [id], Self::meeting_row)
            .optional()
            .ok()
            .flatten()
    }

    /// One write transaction deleting the meeting, its segments and its summary; reload.
    pub fn delete(&mut self, id: &str) {
        let _ = self.write(|c| {
            c.execute("DELETE FROM meeting WHERE id = ?", [id])?;
            c.execute("DELETE FROM segment WHERE meetingId = ?", [id])?;
            c.execute("DELETE FROM summary WHERE meetingId = ?", [id])?;
            Ok(())
        });
        self.reload();
    }

    /// Replaces all segments of a meeting (`idx` = array position, `speaker` left at its
    /// default 0). No reload.
    pub fn save_transcript(&mut self, meeting_id: &str, segments: &[TranscriptSegment]) {
        let _ = self.write(|c| {
            c.execute("DELETE FROM segment WHERE meetingId = ?", [meeting_id])?;
            let mut st = c.prepare(
                r#"INSERT INTO "segment" ("id", "meetingId", "text", "startSeconds", "endSeconds", "idx", "source") VALUES (?,?,?,?,?,?,?)"#,
            )?;
            for (i, s) in segments.iter().enumerate() {
                st.execute(params![s.id, s.meeting_id, s.text, s.start_seconds, s.end_seconds, i as i64, s.source.raw_value()])?;
            }
            Ok(())
        });
    }

    /// `SELECT * FROM "segment" WHERE "meetingId" = ? ORDER BY "idx"`; unknown source → `.unknown`.
    pub fn transcript(&self, meeting_id: &str) -> Vec<TranscriptSegment> {
        let rows = (|| -> rusqlite::Result<Vec<TranscriptSegment>> {
            let mut st = self.conn.prepare(r#"SELECT * FROM "segment" WHERE "meetingId" = ? ORDER BY "idx""#)?;
            st.query_map([meeting_id], Self::segment_row)?.collect()
        })();
        rows.unwrap_or_default()
    }

    /// GRDB `save` of the summary row (update-else-insert of all 6 columns). No reload.
    pub fn save_summary(&mut self, meeting_id: &str, s: &MeetingSummary) {
        let decisions = swift_json::encode_strings(&s.decisions);
        let tasks = swift_json::encode_tasks(&s.tasks);
        let edited = s.edited_at.map(unix);
        let _ = self.write(|c| {
            let changed = c.execute(
                r#"UPDATE "summary" SET "tldr"=?, "decisions"=?, "tasks"=?, "markdown"=?, "editedAt"=? WHERE "meetingId"=?"#,
                params![s.tldr, decisions, tasks, s.markdown, edited, meeting_id],
            )?;
            if changed == 0 {
                c.execute(
                    r#"INSERT INTO "summary" ("meetingId", "tldr", "decisions", "tasks", "markdown", "editedAt") VALUES (?,?,?,?,?,?)"#,
                    params![meeting_id, s.tldr, decisions, tasks, s.markdown, edited],
                )?;
            }
            Ok(())
        });
    }

    /// Fetch by primary key; JSON columns that fail to decode become `[]`.
    pub fn summary(&self, meeting_id: &str) -> Option<MeetingSummary> {
        self.conn
            .query_row(r#"SELECT * FROM "summary" WHERE "meetingId" = ?"#, [meeting_id], Self::summary_row)
            .optional()
            .ok()
            .flatten()
    }

    /// One-time cleanup of the legacy `demo-` meetings (guarded by `ember.purgedDemo` in the app).
    pub fn purge_demo(&mut self) {
        let _ = self.write(|c| {
            c.execute("DELETE FROM segment WHERE meetingId LIKE 'demo-%'", [])?;
            c.execute("DELETE FROM summary WHERE meetingId LIKE 'demo-%'", [])?;
            c.execute("DELETE FROM meeting WHERE id LIKE 'demo-%'", [])?;
            Ok(())
        });
        self.reload();
    }

    /// `dbQueue.write { }` — one immediate transaction, rolled back on error.
    fn write(&mut self, f: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> rusqlite::Result<()> {
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        f(&tx)?;
        tx.commit()
    }
}

impl Default for MeetingStore {
    fn default() -> Self {
        Self::new()
    }
}

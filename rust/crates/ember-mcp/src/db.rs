//! Strictly read-only, consistent reads of `ember.sqlite` while the app may be writing it.
//!
//! Ember keeps GRDB's defaults: rollback journal (`journal_mode = DELETE`) and **busy timeout 0**
//! (specs/08 §2). In that mode an ordinary reader's SHARED lock makes the app's next COMMIT fail
//! immediately with SQLITE_BUSY — and the app swallows the error (`try?`), i.e. it would silently
//! lose a transcript or summary. So this module never takes a lock on a rollback-journal file:
//!
//! * it opens `file:…?immutable=1` with `SQLITE_OPEN_READ_ONLY` (no locks, no journal, no
//!   writes of any kind);
//! * it brackets every read with the file change counter (header bytes 24..28, bumped by every
//!   rollback-mode commit) and the presence of a live `-journal`; when either moved, the read is
//!   discarded and retried — on a byte copy of the file deserialized into memory, so only the
//!   file read (milliseconds) has to fit between two commits, not the query. The app never sees
//!   a lock.
//!
//! A WAL-mode database (not used by Ember today) is opened `mode=ro` instead: WAL readers never
//! block writers, and `immutable` would miss frames still in the `-wal` file.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};

/// How long a read keeps retrying while the app is committing.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum DbError {
    /// No database file (Ember has not recorded anything yet).
    Missing(PathBuf),
    /// The file exists but is not an SQLite database / cannot be read.
    Unreadable(String),
    /// The app kept writing for longer than [`SETTLE_TIMEOUT`].
    Busy,
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Missing(p) => write!(f, "no Ember meetings yet (database not found at {})", p.display()),
            DbError::Unreadable(e) => write!(f, "cannot read the Ember database: {e}"),
            DbError::Busy => write!(f, "the Ember database is busy (the app is saving); retry in a moment"),
        }
    }
}

/// The meeting database at a fixed path.
pub struct Db {
    path: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Header {
    wal: bool,
    change_counter: u32,
}

fn header(path: &Path) -> Result<Header, DbError> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(DbError::Missing(path.to_owned())),
        Err(e) => return Err(DbError::Unreadable(e.to_string())),
    };
    let mut h = [0u8; 100];
    f.read_exact(&mut h).map_err(|_| DbError::Unreadable("file too short".into()))?;
    if &h[..16] != b"SQLite format 3\0" {
        return Err(DbError::Unreadable("not an SQLite database".into()));
    }
    Ok(Header { wal: h[18] == 2 || h[19] == 2, change_counter: u32::from_be_bytes([h[24], h[25], h[26], h[27]]) })
}

/// A rollback journal that is live: non-empty with a non-zero header (DELETE removes it at the
/// end of a commit, TRUNCATE empties it, PERSIST zeroes its header).
fn journal_live(path: &Path) -> bool {
    let mut j = path.as_os_str().to_owned();
    j.push("-journal");
    let Ok(mut f) = File::open(PathBuf::from(j)) else { return false };
    let mut h = [0u8; 8];
    match f.read(&mut h) {
        Ok(0) | Err(_) => false,
        Ok(_) => h.iter().any(|&b| b != 0),
    }
}

/// `file:` URI of a path (RFC 3986 percent-encoding of everything but unreserved and `/`).
fn file_uri(path: &Path, query: &str) -> String {
    let mut s = String::from("file:");
    for b in path.as_os_str().as_encoded_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => s.push(*b as char),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s.push('?');
    s.push_str(query);
    s
}

fn open(uri: &str) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let c = Connection::open_with_flags(uri, flags)?;
    // Defence in depth: refuse any write statement even if a bug issued one.
    c.pragma_update(None, "query_only", true)?;
    Ok(c)
}

impl Db {
    pub fn new(path: PathBuf) -> Db {
        Db { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Runs `f` against a consistent snapshot. `f` may run more than once (it must be pure).
    ///
    /// First try: `f` runs on the file itself (`immutable`). If a commit overlapped it, the next
    /// tries take a byte copy of the file into a private in-memory database (only the file read
    /// must fit between two commits, not the whole query) and run `f` there.
    pub fn read<T>(&self, f: impl Fn(&Connection) -> rusqlite::Result<T>) -> Result<T, DbError> {
        let deadline = Instant::now() + SETTLE_TIMEOUT;
        let mut pause = Duration::from_millis(2);
        let mut copy = false;
        loop {
            let before = header(&self.path)?;
            if before.wal {
                return self.read_wal(&f);
            }
            if !journal_live(&self.path) {
                if copy {
                    let snapshot = self.load_copy();
                    if self.unchanged_since(before)? {
                        return snapshot.and_then(|c| f(&c)).map_err(|e| DbError::Unreadable(e.to_string()));
                    }
                } else {
                    let res = open(&file_uri(&self.path, "immutable=1")).and_then(|c| f(&c));
                    if self.unchanged_since(before)? {
                        return res.map_err(|e| DbError::Unreadable(e.to_string()));
                    }
                    copy = true;
                }
            }
            if Instant::now() >= deadline {
                return Err(DbError::Busy);
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(20));
        }
    }

    /// No commit started or finished since `before` was read.
    fn unchanged_since(&self, before: Header) -> Result<bool, DbError> {
        Ok(header(&self.path)? == before && !journal_live(&self.path))
    }

    /// The whole file deserialized into a private, read-only in-memory database.
    fn load_copy(&self) -> rusqlite::Result<Connection> {
        let io = |e: std::io::Error| rusqlite::Error::ToSqlConversionFailure(Box::new(e));
        let file = File::open(&self.path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len() as usize;
        let mut c = Connection::open_in_memory()?;
        c.deserialize_read_exact(rusqlite::MAIN_DB, file, len, true)?;
        c.pragma_update(None, "query_only", true)?;
        Ok(c)
    }

    fn read_wal<T>(&self, f: &impl Fn(&Connection) -> rusqlite::Result<T>) -> Result<T, DbError> {
        let run = |c: Connection| -> rusqlite::Result<T> {
            c.busy_timeout(Duration::from_secs(2))?;
            f(&c)
        };
        match open(&file_uri(&self.path, "mode=ro")).and_then(run) {
            Ok(v) => Ok(v),
            // No -shm/-wal yet and none can be created read-only: everything is in the main file.
            Err(_) => open(&file_uri(&self.path, "immutable=1"))
                .and_then(|c| f(&c))
                .map_err(|e| DbError::Unreadable(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_escapes_spaces_and_reserved() {
        assert_eq!(
            file_uri(Path::new("/Users/a b/App Support/x?#%.sqlite"), "immutable=1"),
            "file:/Users/a%20b/App%20Support/x%3F%23%25.sqlite?immutable=1"
        );
    }
}

//! The event log's file: `events.db`.
//!
//! Only skiffd opens it, and it holds the file alone
//! (`locking_mode = EXCLUSIVE`). SQLite then keeps the WAL's index in its
//! own memory and maps no `-shm` file. A mapped index on a full disk ends
//! the process with SIGBUS on a copy-on-write filesystem (#325).
//!
//! No `unwrap`, `expect` or slice index on what the file holds: skiffd is
//! built with `panic = "abort"`.

use std::{os::unix::fs::OpenOptionsExt, path::Path};

use rusqlite::{params, Connection, ErrorCode, OptionalExtension};
use skiff_core::events::{LogEvent, V};

/// The schema version this skiffd writes.
pub(super) const VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS events (seq INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, at INTEGER NOT NULL,
                     kind TEXT NOT NULL, session TEXT, task TEXT, body TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS events_task ON events(task, seq);
CREATE INDEX IF NOT EXISTS events_at ON events(at);
CREATE TABLE IF NOT EXISTS subscriptions (name TEXT PRIMARY KEY, cursor INTEGER NOT NULL, seen_at INTEGER);
CREATE TABLE IF NOT EXISTS sources (source TEXT PRIMARY KEY, high INTEGER NOT NULL);
";

/// Why the file did not open.
#[derive(Debug)]
pub(super) enum OpenError {
    /// A newer skiffd wrote it. It is left alone.
    Newer(i64),
    /// Its content is damaged, and proved so.
    Damaged(String),
    /// It cannot be opened or written now.
    Cannot(String),
}

/// One event before it has a number.
#[derive(Debug, Clone)]
pub(super) struct Row {
    pub id: String,
    pub at: u64,
    pub kind: String,
    pub session: Option<String>,
    pub gen: Option<u64>,
    pub task: Option<String>,
    pub data: serde_json::Value,
}

pub(super) struct Db {
    conn: Connection,
    pub log: String,
    /// The newest number, 0 with no event.
    pub head: u64,
    /// The file's last close was clean.
    pub was_clean: bool,
    /// This open has committed, so the file says it is not clean.
    marked: bool,
}

/// `SQLITE_FULL`: the file cannot grow.
pub(super) fn is_full(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if f.code == ErrorCode::DiskFull)
}

/// An I/O or open error. SQLite keeps no system error, so the free space
/// says whether it is the full disk.
pub(super) fn is_io(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if matches!(f.code, ErrorCode::SystemIoFailure | ErrorCode::CannotOpen))
}

fn classify(e: rusqlite::Error) -> OpenError {
    match &e {
        rusqlite::Error::SqliteFailure(f, _) if matches!(f.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => OpenError::Damaged(e.to_string()),
        _ => OpenError::Cannot(e.to_string()),
    }
}

/// The schema version in the file's header, read with no SQLite call, so
/// a file of a newer skiffd keeps every byte. `None`: the file is empty or
/// not there. `Err`: it is not an SQLite file.
fn header_version(path: &Path) -> Result<Option<i64>, OpenError> {
    use std::io::Read;
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(OpenError::Cannot(format!("open {}: {e}", path.display()))),
    };
    let mut head = [0u8; 64];
    let mut n = 0;
    while n < head.len() {
        match f.read(head.get_mut(n..).unwrap_or(&mut [])) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) => return Err(OpenError::Cannot(format!("read {}: {e}", path.display()))),
        }
    }
    if n == 0 {
        return Ok(None);
    }
    if n < head.len() || !head.starts_with(b"SQLite format 3\0") {
        return Err(OpenError::Damaged("the file is not a database".into()));
    }
    let v = head.get(60..64).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_be_bytes).unwrap_or(0);
    Ok(Some(i64::from(v)))
}

fn new_id(at: u64) -> String {
    format!("{at:012x}{:016x}", uuid::Uuid::new_v4().as_u128() as u64)
}

impl Row {
    pub fn new(at: u64, kind: &str, data: serde_json::Value) -> Self {
        Self { id: new_id(at), at, kind: kind.to_string(), session: None, gen: None, task: None, data }
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        if let Some(v) = header_version(path)? {
            if v > VERSION {
                return Err(OpenError::Newer(v));
            }
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| OpenError::Cannot(format!("create {}: {e}", dir.display())))?;
        }
        // An event can hold a folder and a task's text: this account only.
        std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path).map_err(|e| OpenError::Cannot(format!("open {}: {e}", path.display())))?;
        let conn = Connection::open(path).map_err(classify)?;
        // Before the first read: the file is this process's alone, and the
        // WAL's index stays in memory.
        conn.query_row("PRAGMA locking_mode = EXCLUSIVE", [], |_| Ok(())).map_err(classify)?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(classify)?;
        if version > VERSION {
            return Err(OpenError::Newer(version));
        }
        if version == 0 {
            conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;").map_err(classify)?;
        }
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())).map_err(classify)?;
        conn.execute_batch("PRAGMA synchronous = FULL;").map_err(classify)?;
        let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(classify)?;
        if check != "ok" {
            return Err(OpenError::Damaged(check));
        }
        conn.execute_batch(SCHEMA).map_err(classify)?;
        conn.execute_batch(&format!("PRAGMA user_version = {VERSION};")).map_err(classify)?;
        let meta = |k: &str| -> Result<Option<String>, OpenError> {
            conn.query_row("SELECT CAST(v AS TEXT) FROM meta WHERE k = ?1", [k], |r| r.get(0)).optional().map_err(classify)
        };
        let log = match meta("log_id")? {
            Some(id) => id,
            None => {
                let id = format!("{:016x}", uuid::Uuid::new_v4().as_u128() as u64);
                conn.execute("INSERT INTO meta (k, v) VALUES ('log_id', ?1)", [&id]).map_err(classify)?;
                conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('clean', 1)", []).map_err(classify)?;
                id
            }
        };
        let was_clean = meta("clean")?.as_deref() != Some("0");
        let head: i64 = conn.query_row("SELECT coalesce(max(seq), 0) FROM events", [], |r| r.get(0)).map_err(classify)?;
        // A pruned log keeps its numbers: the next one follows the last given.
        let last: i64 = meta("last_seq")?.and_then(|v| v.parse().ok()).unwrap_or(0);
        Ok(Self { conn, log, head: head.max(last).max(0) as u64, was_clean, marked: false })
    }

    /// Appends `rows` and stores `cursors` and the places in `sources`, in one transaction. Each row
    /// gets the next number. A row whose id the log holds is skipped: an
    /// ingest that repeats a read adds nothing. `hold` runs inside the
    /// transaction, before the commit (the tests' pause point). Returns the
    /// new head.
    pub fn commit(&mut self, rows: &[Row], cursors: &[(String, u64)], sources: &[(&str, i64)], now: u64, hold: impl FnOnce()) -> rusqlite::Result<u64> {
        let tx = self.conn.transaction()?;
        if !self.marked {
            tx.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('clean', 0)", [])?;
        }
        let mut head = self.head;
        for r in rows {
            let body = serde_json::json!({ "gen": r.gen, "data": r.data }).to_string();
            let n = tx.execute(
                "INSERT OR IGNORE INTO events (seq, id, at, kind, session, task, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![(head + 1) as i64, r.id, r.at as i64, r.kind, r.session, r.task, body],
            )?;
            head += n as u64;
        }
        if head != self.head {
            tx.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('last_seq', ?1)", [head as i64])?;
        }
        for (name, cursor) in cursors {
            tx.execute(
                "INSERT INTO subscriptions (name, cursor, seen_at) VALUES (?1, ?2, ?3) ON CONFLICT(name) DO UPDATE SET cursor = ?2, seen_at = ?3",
                params![name, *cursor as i64, now as i64],
            )?;
        }
        for (source, high) in sources {
            tx.execute("INSERT INTO sources (source, high) VALUES (?1, ?2) ON CONFLICT(source) DO UPDATE SET high = ?2", params![source, high])?;
        }
        hold();
        tx.commit()?;
        self.marked = true;
        self.head = head;
        Ok(head)
    }

    /// Folds the WAL into the file and cuts it to nothing.
    pub fn fold(&self) {
        let _ = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }

    /// The file takes no page past the `pages` it has, so a commit that
    /// needs one gets `SQLITE_FULL`, as on a full disk.
    #[cfg(test)]
    pub fn no_more_pages(&self) {
        let pages: i64 = self.conn.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap_or(0);
        let _ = self.conn.query_row(&format!("PRAGMA max_page_count = {pages}"), [], |_| Ok(()));
    }

    /// Marks the close clean and folds the WAL into the file.
    pub fn close(self) {
        let _ = self.conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('clean', 1)", []);
        let _ = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }

    /// A write that tests the file: the time of this probe.
    pub fn probe(&self, now: u64) -> rusqlite::Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('probe_at', ?1)", [now as i64]).map(|_| ())
    }

    pub fn set_meta(&self, k: &str, v: &str) -> rusqlite::Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)", params![k, v]).map(|_| ())
    }

    pub fn meta(&self, k: &str) -> Option<String> {
        self.conn.query_row("SELECT CAST(v AS TEXT) FROM meta WHERE k = ?1", [k], |r| r.get(0)).optional().ok().flatten()
    }

    /// The oldest number kept, 0 with no event.
    pub fn oldest(&self) -> u64 {
        self.conn.query_row("SELECT coalesce(min(seq), 0) FROM events", [], |r| r.get::<_, i64>(0)).map(|n| n.max(0) as u64).unwrap_or(0)
    }

    /// The time of the oldest event kept, 0 with none.
    pub fn oldest_at(&self) -> u64 {
        self.conn.query_row("SELECT coalesce(min(at), 0) FROM events", [], |r| r.get::<_, i64>(0)).map(|n| n.max(0) as u64).unwrap_or(0)
    }

    pub fn cursors(&self) -> Vec<(String, u64)> {
        let Ok(mut st) = self.conn.prepare("SELECT name, cursor FROM subscriptions ORDER BY name") else { return Vec::new() };
        let Ok(it) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64))) else { return Vec::new() };
        it.filter_map(Result::ok).collect()
    }

    /// The last row read of `source`. `None`: none yet.
    pub fn source(&self, source: &str) -> Option<i64> {
        self.conn.query_row("SELECT high FROM sources WHERE source = ?1", [source], |r| r.get(0)).optional().ok().flatten()
    }

    /// The id of the event numbered `seq`.
    pub fn id_at(&self, seq: u64) -> Option<String> {
        self.conn.query_row("SELECT id FROM events WHERE seq = ?1", [seq as i64], |r| r.get(0)).optional().ok().flatten()
    }

    /// Up to `limit` events after `after`, in order. `tasks`: only theirs.
    pub fn read(&self, after: u64, limit: usize, tasks: &[String]) -> rusqlite::Result<Vec<LogEvent>> {
        let row = |r: &rusqlite::Row| -> rusqlite::Result<(i64, String, i64, String, Option<String>, Option<String>, String)> {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        };
        let cols = "seq, id, at, kind, session, task, body";
        let mut raw: Vec<(i64, String, i64, String, Option<String>, Option<String>, String)> = Vec::new();
        if tasks.is_empty() {
            let mut st = self.conn.prepare(&format!("SELECT {cols} FROM events WHERE seq > ?1 ORDER BY seq LIMIT ?2"))?;
            for r in st.query_map(params![after as i64, limit as i64], row)? {
                raw.push(r?);
            }
        } else {
            let mut st = self.conn.prepare(&format!("SELECT {cols} FROM events WHERE task = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3"))?;
            for task in tasks {
                for r in st.query_map(params![task, after as i64, limit as i64], row)? {
                    raw.push(r?);
                }
            }
            raw.sort_by_key(|r| r.0);
            raw.truncate(limit);
        }
        Ok(raw
            .into_iter()
            .map(|(seq, id, at, kind, session, task, body)| {
                let body: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                LogEvent {
                    v: V,
                    id,
                    log: self.log.clone(),
                    seq: seq.max(0) as u64,
                    at: at.max(0) as u64,
                    kind,
                    session,
                    gen: body.get("gen").and_then(serde_json::Value::as_u64),
                    task,
                    data: body.get("data").cloned().unwrap_or_default(),
                }
            })
            .collect())
    }

    /// Removes the events older than `before` (Unix ms) and gives the
    /// pages back to the disk. Returns how many went.
    pub fn prune(&self, before: u64) -> rusqlite::Result<usize> {
        let n = self.conn.execute("DELETE FROM events WHERE at < ?1", [i64::try_from(before).unwrap_or(i64::MAX)])?;
        if n > 0 {
            self.conn.execute_batch("PRAGMA incremental_vacuum;")?;
        }
        Ok(n)
    }
}

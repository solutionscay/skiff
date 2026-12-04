//! The ledger's journal becomes events (#319).
//!
//! On the events thread, read-only. When the ledger file changed, the rows
//! after the last one read become `task.changed` events, each with its
//! journal row's id as the event's id, so a read that repeats after a crash
//! adds nothing. The place in the journal moves in the same transaction as
//! the events. A log that does not write loses no change: the rows wait in
//! the journal.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use skiff_core::events::{IngestStatus, FAILED, NO_JOURNAL, OK, TASK_CHANGED};

use super::db::Row;

/// The name of the ledger in the log's `sources` table.
pub(super) const SOURCE: &str = "ledger";
/// How often the ledger's stamp is read.
const EVERY: Duration = Duration::from_secs(2);
/// The most journal rows in one read.
const ROWS: usize = 500;

/// What one read found.
pub(super) struct Batch {
    pub rows: Vec<Row>,
    /// The last journal row read: the new place.
    pub high: i64,
    /// The journal's highest number is below the place: the file was put
    /// back from a copy.
    pub rewound: bool,
    /// The read was full: more rows wait.
    pub more: bool,
}

pub(super) struct Ingest {
    file: Option<PathBuf>,
    /// The stamp of the file when the journal was last read to its end.
    stamp: Option<String>,
    next: Instant,
    pub status: Option<IngestStatus>,
}

fn parse(text: Option<String>) -> Value {
    text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

impl Ingest {
    pub fn new() -> Self {
        Self { file: skiff_client::ledger::path().ok(), stamp: None, next: Instant::now(), status: None }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.file.as_ref().map(|_| self.next)
    }

    /// The next read is due: the time came and the file changed.
    pub fn due(&mut self) -> bool {
        let Some(file) = self.file.as_ref() else { return false };
        if Instant::now() < self.next {
            return false;
        }
        self.next = Instant::now() + EVERY;
        if !file.exists() {
            self.status = None;
            return false;
        }
        self.stamp.as_deref() != Some(skiff_client::ledger::stamp(file).as_str())
    }

    /// The rows after `high`. `None`: the ledger has no journal.
    pub fn read(&mut self, high: i64) -> Option<Batch> {
        let file = self.file.clone()?;
        // Before the read: a change that comes during it gives another stamp.
        let stamp = skiff_client::ledger::stamp(&file);
        match read(&file, high) {
            Ok(Some((batch, top))) => {
                if !batch.more {
                    self.stamp = Some(stamp);
                } else {
                    self.next = Instant::now();
                }
                self.status = Some(IngestStatus { state: OK.into(), high: batch.high.max(0) as u64, journal: top.max(0) as u64, error: None });
                Some(batch)
            }
            Ok(None) => {
                self.stamp = Some(stamp);
                self.status = Some(IngestStatus { state: NO_JOURNAL.into(), high: 0, journal: 0, error: None });
                None
            }
            Err(e) => {
                let (at, journal) = self.status.as_ref().map_or((high.max(0) as u64, 0), |s| (s.high, s.journal));
                self.status = Some(IngestStatus { state: FAILED.into(), high: at, journal, error: Some(e.to_string()) });
                None
            }
        }
    }

    /// The log wrote the batch: the status shows the new place.
    pub fn wrote(&mut self, high: i64) {
        if let Some(s) = self.status.as_mut() {
            s.high = high.max(0) as u64;
        }
    }

    /// The log did not write the batch: it is read again.
    pub fn retry(&mut self) {
        self.stamp = None;
    }
}

fn read(file: &std::path::Path, high: i64) -> rusqlite::Result<Option<(Batch, i64)>> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(Duration::from_secs(2))?;
    let has: i64 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'journal'", [], |r| r.get(0))?;
    if has == 0 {
        return Ok(None);
    }
    // The highest number ever given, also after the old rows were pruned.
    let given: Option<i64> = db.query_row("SELECT seq FROM sqlite_sequence WHERE name = 'journal'", [], |r| r.get(0)).optional()?;
    let top: i64 = given.unwrap_or(0).max(db.query_row("SELECT coalesce(max(n), 0) FROM journal", [], |r| r.get(0))?);
    if top < high {
        return Ok(Some((Batch { rows: Vec::new(), high: top, rewound: true, more: false }, top)));
    }
    let mut st = db.prepare(
        "SELECT n, id, CAST(round((julianday(at) - 2440587.5) * 86400000) AS INTEGER), op, uid, before, after
         FROM journal WHERE n > ?1 ORDER BY n LIMIT ?2",
    )?;
    let mut rows = Vec::new();
    let mut last = high;
    let found = st.query_map(rusqlite::params![high, ROWS as i64], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?))
    })?;
    for row in found {
        let (n, id, at, op, uid, before, after) = row?;
        last = n;
        rows.push(Row {
            id,
            at: at.unwrap_or(0).max(0) as u64,
            kind: TASK_CHANGED.to_string(),
            session: None,
            gen: None,
            task: uid,
            data: json!({ "op": op, "before": parse(before), "after": parse(after) }),
        });
    }
    let more = rows.len() == ROWS;
    Ok(Some((Batch { rows, high: last, rewound: false, more }, top)))
}

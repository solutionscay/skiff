//! `session-log.db`: the schema, the batched writes, the reads at start and
//! the prune. skiffd is its only writer.

use std::{os::unix::fs::OpenOptionsExt, path::Path};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

use super::rows::{Key, Row, SessionRow, EXIT, SHELL, START};

/// The schema this build writes. A newer file is left alone.
pub(crate) const VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sessions (
  id          TEXT NOT NULL,
  started_at  INTEGER NOT NULL,
  ended_at    INTEGER,
  actor       TEXT,
  agent       TEXT,
  name        TEXT,
  cwd         TEXT NOT NULL,
  PRIMARY KEY (id, started_at)
);
CREATE TABLE IF NOT EXISTS transitions (
  session  TEXT NOT NULL,
  at       INTEGER NOT NULL,
  state    TEXT NOT NULL,
  cause    TEXT,
  kind     TEXT,
  msg      TEXT,
  code     INTEGER
);
CREATE INDEX IF NOT EXISTS transitions_at ON transitions(at);
CREATE INDEX IF NOT EXISTS transitions_session ON transitions(session, at);
";

/// One write, applied in the next transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Session(SessionRow),
    Row(Row),
    /// The session's exit row ended it at `at`.
    Ended { id: String, started_at: u64, at: u64 },
    Name { id: String, started_at: u64, name: Option<String> },
    Agent { id: String, started_at: u64, agent: Option<String> },
    Actor { id: String, started_at: u64, actor: Option<String> },
}

/// A session with no exit row: what a start finds open.
#[derive(Debug)]
pub(crate) struct Open {
    pub id: String,
    pub started_at: u64,
    pub actor: Option<String>,
    pub agent: Option<String>,
    pub name: Option<String>,
    /// Its newest row's key.
    pub last: Key,
}

pub(crate) struct Db {
    conn: Connection,
}

impl Db {
    /// Opens the log, made private to this account, with the schema. A new
    /// file gets incremental vacuum before its tables, so a prune shrinks it.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        // Wait messages can hold what a program printed: this account only.
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("open {}", path.display()))?;
        let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > VERSION {
            bail!("{} has schema {version}; this skiffd writes {VERSION}", path.display());
        }
        if version == 0 {
            conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
        }
        let db = Self { conn };
        if !db.no_wal() {
            tracing::info!("session log: a reader has the file open, so it keeps its WAL for now");
        }
        db.conn.execute_batch(SCHEMA)?;
        db.conn.execute_batch(&format!("PRAGMA user_version = {VERSION};"))?;
        Ok(db)
    }

    /// Takes the file out of WAL mode. A WAL has an index that SQLite maps
    /// into this process and into each reader (`session-log.db-shm`). On a
    /// full disk a write to a mapped page can end the process (SIGBUS on a
    /// copy-on-write file system, #325). A rollback journal has no mapped
    /// file, and skiff-host still reads the log while skiffd writes it. A
    /// file that an older skiffd made changes only while no reader has it
    /// open, so the prune tries again. `true`: the file has no WAL.
    pub fn no_wal(&self) -> bool {
        self.conn.query_row("PRAGMA journal_mode = TRUNCATE", [], |r| r.get::<_, String>(0)).is_ok_and(|mode| mode != "wal")
    }

    /// Writes `ops` in one transaction.
    pub fn write(&mut self, ops: &[Op]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for op in ops {
            match op {
                Op::Session(s) => {
                    tx.execute(
                        "INSERT OR IGNORE INTO sessions (id, started_at, actor, agent, name, cwd) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![s.id, s.started_at as i64, s.actor, s.agent, s.name, s.cwd],
                    )?;
                }
                Op::Row(r) => {
                    tx.execute(
                        "INSERT INTO transitions (session, at, state, cause, kind, msg, code) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![r.session, r.at as i64, r.key.state, r.key.cause, r.key.kind, r.msg, r.code],
                    )?;
                }
                Op::Ended { id, started_at, at } => {
                    tx.execute("UPDATE sessions SET ended_at = ?3 WHERE id = ?1 AND started_at = ?2", params![id, *started_at as i64, *at as i64])?;
                }
                Op::Name { id, started_at, name } => {
                    tx.execute("UPDATE sessions SET name = ?3 WHERE id = ?1 AND started_at = ?2", params![id, *started_at as i64, name])?;
                }
                Op::Agent { id, started_at, agent } => {
                    tx.execute("UPDATE sessions SET agent = ?3 WHERE id = ?1 AND started_at = ?2", params![id, *started_at as i64, agent])?;
                }
                Op::Actor { id, started_at, actor } => {
                    tx.execute("UPDATE sessions SET actor = ?3 WHERE id = ?1 AND started_at = ?2", params![id, *started_at as i64, actor])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The time of the newest row, 0 in an empty log.
    pub fn newest(&self) -> Result<u64> {
        let at: Option<i64> = self.conn.query_row("SELECT MAX(at) FROM transitions", [], |r| r.get(0))?;
        Ok(at.unwrap_or(0).max(0) as u64)
    }

    /// The sessions with no exit row, each with its newest row's key.
    pub fn open_sessions(&self) -> Result<Vec<Open>> {
        let mut stmt = self.conn.prepare("SELECT id, started_at, actor, agent, name FROM sessions WHERE ended_at IS NULL")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<Vec<(String, i64, Option<String>, Option<String>, Option<String>)>>>()?;
        let mut last = self.conn.prepare(
            "SELECT state, cause, kind FROM transitions WHERE session = ?1 AND at >= ?2 ORDER BY at DESC, rowid DESC LIMIT 1",
        )?;
        let mut out = Vec::new();
        for (id, started_at, actor, agent, name) in rows {
            let key = last
                .query_row(params![id, started_at], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))
                .optional()?
                .map_or_else(Key::start, |(state, cause, kind)| Key { state: state_name(&state), cause, kind });
            out.push(Open { id, started_at: started_at.max(0) as u64, actor, agent, name, last: key });
        }
        Ok(out)
    }

    /// A row for the session `(id, started_at)` exists, open or ended.
    pub fn has_session(&self, id: &str, started_at: u64) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM sessions WHERE id = ?1 AND started_at = ?2", params![id, started_at as i64], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Drops rows older than `cutoff` (Unix ms) and sessions that ended
    /// before it, then gives the freed pages back to the file system. Each
    /// session that runs across the cutoff keeps its last row before it: its
    /// state where the kept rows start, as a wait that began before it.
    pub fn prune(&mut self, cutoff: u64) -> Result<usize> {
        let cutoff = cutoff as i64;
        let tx = self.conn.transaction()?;
        let rows = tx.execute(
            "DELETE FROM transitions WHERE at < ?1 AND rowid NOT IN (\
               SELECT b FROM (SELECT (SELECT t.rowid FROM transitions t WHERE t.session = s.id AND t.at >= s.started_at AND t.at < ?1 \
                                      ORDER BY t.at DESC, t.rowid DESC LIMIT 1) AS b \
                              FROM sessions s WHERE s.started_at < ?1 AND (s.ended_at IS NULL OR s.ended_at >= ?1)) \
               WHERE b IS NOT NULL)",
            params![cutoff],
        )?;
        tx.execute("DELETE FROM sessions WHERE ended_at IS NOT NULL AND ended_at < ?1", params![cutoff])?;
        tx.commit()?;
        self.conn.execute_batch("PRAGMA incremental_vacuum;")?;
        // A file that kept its WAL at the open: try again, else fold what the WAL holds.
        if !self.no_wal() {
            self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        }
        Ok(rows)
    }
}

/// A stored state as this build names it. One a newer build wrote reads as idle.
fn state_name(s: &str) -> &'static str {
    match s {
        START => START,
        "working" => "working",
        "waiting" => "waiting",
        SHELL => SHELL,
        EXIT => EXIT,
        _ => "idle",
    }
}

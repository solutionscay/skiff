//! The watcher's outbox: the facts and notes to tell each Skipper, in the
//! ledger. See [`skiff_client::ledger::OUTBOX`] for the table and its rules.

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use rusqlite::{params, Connection};

use super::NOW;

/// One row that waits to be told.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    /// The fact's key. `None`: a note a command left.
    pub key: Option<String>,
    pub text: String,
}

/// Opens the outbox of the ledger at `file`. `None`: no ledger yet, so
/// nothing to tell and nothing to write.
pub fn open(file: &Path) -> Result<Option<Connection>> {
    if !file.exists() {
        return Ok(None);
    }
    Ok(Some(skiff_client::ledger::open_write(file)?))
}

/// Makes the keyed rows of `owner` the facts that are true now. `tell`: each
/// fact's key and text; one not in the outbox yet is added. `keep`: keys of
/// facts that cannot be read now and may still be true; their rows stay. A
/// row with any other key goes: its fact is no longer true. A row that
/// still waits takes the fact's newest text. Returns the keys added.
pub fn sync(db: &mut Connection, owner: &str, tell: &[(String, String)], keep: &HashSet<String>) -> Result<Vec<String>> {
    let tx = db.transaction()?;
    let mut added = Vec::new();
    let mut live: HashSet<&str> = keep.iter().map(String::as_str).collect();
    for (key, text) in tell {
        live.insert(key);
        let n = tx.execute(&format!("INSERT OR IGNORE INTO outbox (owner, key, text, at) VALUES (?1, ?2, ?3, {NOW})"), params![owner, key, text])?;
        if n == 1 {
            added.push(key.clone());
        } else {
            tx.execute("UPDATE outbox SET text = ?3 WHERE owner = ?1 AND key = ?2 AND delivered_at IS NULL AND text <> ?3", params![owner, key, text])?;
        }
    }
    let have: Vec<(i64, String)> = {
        let mut st = tx.prepare("SELECT id, key FROM outbox WHERE owner = ?1 AND key IS NOT NULL")?;
        let it = st.query_map([owner], |r| Ok((r.get(0)?, r.get(1)?)))?;
        it.collect::<rusqlite::Result<_>>()?
    };
    for (id, _) in have.iter().filter(|(_, k)| !live.contains(k.as_str())) {
        tx.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
    }
    tx.commit()?;
    Ok(added)
}

/// Leaves a note for `owner`: told once, then removed.
pub fn note(db: &Connection, owner: &str, text: &str) -> Result<()> {
    skiff_client::ledger::add_note_for(db, owner, text)
}

/// The rows of `owner` that wait, oldest first.
pub fn waiting(db: &Connection, owner: &str) -> Result<Vec<Entry>> {
    let mut st = db.prepare("SELECT id, key, text FROM outbox WHERE owner = ?1 AND delivered_at IS NULL ORDER BY id")?;
    let it = st.query_map([owner], |r| Ok(Entry { id: r.get(0)?, key: r.get(1)?, text: r.get(2)? }))?;
    Ok(it.collect::<rusqlite::Result<_>>()?)
}

/// The Skipper took the message that carried the rows `ids`: a fact keeps
/// its row, marked, so it is not told again while it is true; a note goes.
pub fn delivered(db: &mut Connection, ids: &[i64]) -> Result<()> {
    let tx = db.transaction()?;
    for id in ids {
        tx.execute("DELETE FROM outbox WHERE id = ?1 AND key IS NULL", [id])?;
        tx.execute(&format!("UPDATE outbox SET delivered_at = {NOW} WHERE id = ?1"), [id])?;
    }
    tx.commit()?;
    Ok(())
}

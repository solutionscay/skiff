//! The watcher's outbox: the facts and notes to tell each Skipper, in the
//! ledger. See [`skiff_client::ledger::OUTBOX`] for the table and its rules.
//!
//! A row is a notice, in one of three states. Queued: it waits to reach the
//! Skipper. Delivered: it reached the Skipper's context, in a `[watch]`
//! message or from `skiff inbox`. Processed: the Skipper acted. A fact that
//! is no longer true is processed with no ack: [`sync`] removes its row. A
//! delivered fact that is not processed goes in again, [`REPEATS`] times,
//! and then the person is told.

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use rusqlite::{params, Connection};
use skiff_core::session::SessionInfo;

use super::NOW;

/// One row that waits to be told.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    /// The fact's key. `None`: a note a command left.
    pub key: Option<String>,
    pub text: String,
}

/// How often a delivered notice that is not processed goes in again.
pub const REPEATS: i64 = 3;
/// The wait before the first repeat, after the Skipper's turn ended. Each
/// later wait is twice the one before: 2, 4 and 8 minutes.
pub const REPEAT_MS: i64 = 2 * 60 * 1000;
/// A notice that could not be delivered for this long is told to the person.
pub const UNDELIVERED_S: i64 = 10 * 60;
/// The key of the notice a Skipper of generation `gen` gets for the work
/// that was open when it started.
pub fn recovery_key(gen: i64) -> String {
    format!("recovery:{gen}")
}

/// One notice that is not processed, as `skiff inbox` and `skiff status` show it.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub id: i64,
    pub text: String,
    /// It reached the Skipper. Else it is queued.
    pub delivered: bool,
    /// The watcher marked it overdue.
    pub escalated: bool,
    /// Seconds since it was queued, or since it was delivered.
    pub age_s: i64,
}

/// Opens the outbox of the ledger at `file`. `None`: no ledger yet, so
/// nothing to tell and nothing to write.
pub fn open(file: &Path) -> Result<Option<Connection>> {
    if !file.exists() {
        return Ok(None);
    }
    Ok(Some(skiff_client::ledger::open_write(file)?))
}

pub fn pending_key(s: &SessionInfo, uid: &str) -> String {
    format!("pending:{}:{}:{uid}:{}", s.id, s.generation().unwrap_or(0), s.turn.seq)
}

fn turn_prefix(kind: &str, s: &SessionInfo) -> String {
    format!("{kind}:{}:{}:", s.id, s.generation().unwrap_or(0))
}

pub fn turn_key(s: &SessionInfo) -> String {
    format!("{}{}", turn_prefix("turn", s), s.turn.seq)
}

pub fn after_prompt_key(s: &SessionInfo) -> String {
    format!("{}{}", turn_prefix("after-prompt", s), s.turn.seq)
}

/// The daemon can be ahead of the watcher's last ledger sync. Acknowledge
/// turns through the one we observed, only for this pane generation.
pub fn seen(db: &Connection, s: &SessionInfo) -> Result<()> {
    db.execute(
        &format!("UPDATE outbox SET processed_at = {NOW}, escalated_at = NULL, next_at = NULL
                  WHERE processed_at IS NULL AND (
                    (substr(key, 1, length(?1)) = ?1 AND CAST(substr(key, length(?1) + 1) AS INTEGER) <= ?3)
                 OR (substr(key, 1, length(?2)) = ?2 AND CAST(substr(key, length(?2) + 1) AS INTEGER) <= ?3))"),
        params![turn_prefix("turn", s), turn_prefix("after-prompt", s), i64::try_from(s.turn.seq)?],
    )?;
    Ok(())
}

/// Makes the keyed rows of `owner` the facts that are true now. `tell`: each
/// fact's key and text; one not in the outbox yet is added. `keep`: keys of
/// facts that cannot be read now and may still be true; their rows stay.
/// `retired` closes an existing row but keeps its key for deduplication. A
/// row with any other key goes: its fact is no longer true. A row that
/// still waits takes the fact's newest text. Returns the keys added.
pub fn sync(db: &mut Connection, owner: &str, tell: &[(String, String)], keep: &HashSet<String>, retired: &HashSet<String>) -> Result<Vec<String>> {
    let tx = db.transaction()?;
    let mut added = Vec::new();
    let mut live: HashSet<&str> = keep.iter().map(String::as_str).collect();
    for (key, text) in tell {
        live.insert(key);
        // A restarted watcher no longer remembers the prompt. Preserve the
        // existing notice and its delivery state for this same pane turn.
        if let Some(turn) = key.strip_prefix("turn:") {
            tx.execute(
                "UPDATE outbox SET key = ?3 WHERE owner = ?1 AND key = ?2
                 AND NOT EXISTS (SELECT 1 FROM outbox WHERE owner = ?1 AND key = ?3)",
                params![owner, format!("after-prompt:{turn}"), key],
            )?;
        }
        // Not INSERT OR IGNORE: an ignored insert still takes an id, so a
        // fact that stays true would move the notice ids at each step.
        let n = tx.execute(
            &format!("INSERT INTO outbox (owner, key, text, at) SELECT ?1, ?2, ?3, {NOW} WHERE NOT EXISTS (SELECT 1 FROM outbox WHERE owner = ?1 AND key = ?2)"),
            params![owner, key, text],
        )?;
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
    for (id, key) in have {
        if retired.contains(&key) {
            tx.execute(
                &format!("UPDATE outbox SET processed_at = {NOW}, escalated_at = NULL, next_at = NULL
                          WHERE id = ?1 AND processed_at IS NULL"),
                [id],
            )?;
        } else if !live.contains(key.as_str()) {
            tx.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
        }
    }
    tx.commit()?;
    Ok(added)
}

/// Leaves a note for `owner`: told once, then removed.
pub fn note(db: &Connection, owner: &str, text: &str) -> Result<()> {
    skiff_client::ledger::add_note_for(db, owner, text)
}

/// The rows of `owner` eligible for automatic delivery, oldest first.
pub fn waiting(db: &Connection, owner: &str) -> Result<Vec<Entry>> {
    let mut st = db.prepare("SELECT id, key, text FROM outbox WHERE owner = ?1 AND delivered_at IS NULL AND processed_at IS NULL AND inbox_only IS NULL ORDER BY id")?;
    let it = st.query_map([owner], |r| Ok(Entry { id: r.get(0)?, key: r.get(1)?, text: r.get(2)? }))?;
    Ok(it.collect::<rusqlite::Result<_>>()?)
}

/// Commit before writing to the terminal. If the watcher dies during the
/// paste, the inbox still has the notice but a successor cannot paste it
/// again. An inbox read, ack or takeover can invalidate the whole batch.
pub fn claim(db: &mut Connection, owner: &str, new: &[Entry], again: &[Entry], now: i64) -> Result<bool> {
    let tx = db.transaction()?;
    for (rows, repeat) in [(new, false), (again, true)] {
        for row in rows {
            let changed = tx.execute(
                "UPDATE outbox SET inbox_only = 1
                 WHERE id = ?1 AND owner = ?2 AND processed_at IS NULL AND inbox_only IS NULL
                   AND (delivered_at IS NOT NULL) = ?3 AND (NOT ?3 OR next_at <= ?4)",
                params![row.id, owner, repeat, now],
            )?;
            if changed == 0 {
                return Ok(false); // Drop rolls back earlier rows too.
            }
        }
    }
    tx.commit()?;
    Ok(true)
}

/// Only a definite refusal guarantees that no input entered the pane.
pub fn release(db: &mut Connection, owner: &str, ids: &[i64]) -> Result<()> {
    let tx = db.transaction()?;
    for id in ids {
        tx.execute("UPDATE outbox SET inbox_only = NULL WHERE owner = ?1 AND id = ?2 AND processed_at IS NULL", params![owner, id])?;
    }
    tx.commit()?;
    Ok(())
}

/// The Skipper of `owner` of generation `gen` took the message that
/// carried the rows `ids`, or `skiff inbox` printed them: a fact keeps its
/// row, marked delivered, so it is not told again while it is true; a note
/// goes. A row that went in again counts one more repeat. A row that is no
/// longer `owner`'s stays as it is: a takeover moved it after it was read,
/// and its new owner has not seen it.
pub fn delivered(db: &mut Connection, owner: &str, ids: &[i64], gen: Option<i64>) -> Result<()> {
    finish(db, owner, ids, gen, true, false)
}

/// A paste without a confirmed turn can still be in the input box. Keep
/// both notes and facts for the inbox alone until read or acknowledged.
pub fn settle(db: &mut Connection, owner: &str, ids: &[i64], gen: Option<i64>, confirmed: bool) -> Result<()> {
    finish(db, owner, ids, gen, confirmed, true)
}

fn finish(db: &mut Connection, owner: &str, ids: &[i64], gen: Option<i64>, confirmed: bool, claimed: bool) -> Result<()> {
    let tx = db.transaction()?;
    for id in ids {
        if !confirmed {
            tx.execute(
                "UPDATE outbox SET inbox_only = 1, delivered_at = NULL, next_at = NULL
                 WHERE id = ?1 AND owner = ?2 AND processed_at IS NULL AND inbox_only IS NOT NULL",
                params![id, owner],
            )?;
            continue;
        }
        if tx.execute("DELETE FROM outbox WHERE id = ?1 AND owner = ?2 AND key IS NULL", params![id, owner])? != 0 {
            continue;
        }
        tx.execute(
            &format!("UPDATE outbox SET inbox_only = NULL, repeats = CASE WHEN delivered_at IS NULL THEN repeats ELSE coalesce(repeats, 0) + 1 END, delivered_at = {NOW}, escalated_at = NULL, next_at = NULL, told_gen = ?3 WHERE id = ?1 AND owner = ?2 AND processed_at IS NULL AND (NOT ?4 OR inbox_only IS NOT NULL)"),
            params![id, owner, gen, claimed],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Sets when each delivered fact of `owner` that is not processed is due
/// again, once the Skipper's turn ended at `ended` (Unix ms): the later of
/// that and its delivery, plus the wait for its next repeat. After the last
/// repeat it is due at once, for the person. A row with a time keeps it.
pub fn schedule(db: &Connection, owner: &str, ended: i64) -> Result<()> {
    db.execute(
        "UPDATE outbox SET next_at = max(?2, CAST(strftime('%s', delivered_at) AS INTEGER) * 1000)
           + CASE WHEN coalesce(repeats, 0) >= ?3 THEN 0 ELSE ?4 * (1 << coalesce(repeats, 0)) END
         WHERE owner = ?1 AND key IS NOT NULL AND delivered_at IS NOT NULL AND processed_at IS NULL AND next_at IS NULL",
        params![owner, ended, REPEATS, REPEAT_MS],
    )?;
    Ok(())
}

/// The delivered facts of `owner` that are not processed and are due again
/// at `now` (Unix ms), oldest first.
pub fn due(db: &Connection, owner: &str, now: i64) -> Result<Vec<Entry>> {
    let mut st = db.prepare(
        "SELECT id, key, text FROM outbox WHERE owner = ?1 AND key IS NOT NULL AND delivered_at IS NOT NULL AND processed_at IS NULL
         AND inbox_only IS NULL AND coalesce(repeats, 0) < ?2 AND next_at <= ?3 ORDER BY id",
    )?;
    let it = st.query_map(params![owner, REPEATS, now], |r| Ok(Entry { id: r.get(0)?, key: r.get(1)?, text: r.get(2)? }))?;
    Ok(it.collect::<rusqlite::Result<_>>()?)
}

/// The notices of `owner` to tell the person of now, each once: a fact
/// that went in again [`REPEATS`] times and is still not processed, and a
/// notice that could not be delivered for [`UNDELIVERED_S`].
pub fn to_escalate(db: &Connection, owner: &str, now: i64) -> Result<Vec<Entry>> {
    let mut st = db.prepare(
        "SELECT id, key, text FROM outbox WHERE owner = ?1 AND processed_at IS NULL AND escalated_at IS NULL AND (
           (delivered_at IS NOT NULL AND coalesce(repeats, 0) >= ?2 AND next_at <= ?3)
           OR (delivered_at IS NULL AND CAST(strftime('%s', 'now') AS INTEGER) - CAST(strftime('%s', at) AS INTEGER) >= ?4)
         ) ORDER BY id",
    )?;
    let it = st.query_map(params![owner, REPEATS, now, UNDELIVERED_S], |r| Ok(Entry { id: r.get(0)?, key: r.get(1)?, text: r.get(2)? }))?;
    Ok(it.collect::<rusqlite::Result<_>>()?)
}

/// Keep the same alert key through registration retries and watcher restarts.
pub fn escalated(db: &Connection, ids: &[i64]) -> Result<()> {
    for id in ids {
        db.execute("UPDATE outbox SET escalated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                    WHERE id = ?1 AND escalated_at IS NULL AND processed_at IS NULL", [id])?;
    }
    Ok(())
}

/// Only the count and a sortable key leave the ledger, never notice text.
pub fn overdue(db: &Connection, owner: &str) -> Result<Option<skiff_core::session::WatchOverdue>> {
    let status = db.query_row(
        "SELECT count(*), max(escalated_at || printf('-%020d', id)) FROM outbox
         WHERE owner = ?1 AND processed_at IS NULL AND escalated_at IS NOT NULL
           AND (delivered_at IS NULL OR repeats >= ?2)",
        params![owner, REPEATS],
        |r| Ok(skiff_core::session::WatchOverdue { count: r.get::<_, i64>(0)? as u64, alert: r.get(1)? }),
    )?;
    Ok((status.count > 0).then_some(status))
}

/// The Skipper of `owner` now has generation `gen`: each delivered notice
/// that is not processed, and that a Skipper of another generation took, is
/// queued again. That Skipper's context is gone. Returns how many.
pub fn requeue(db: &Connection, owner: &str, gen: i64) -> Result<usize> {
    skiff_client::ledger::requeue_notices(db, owner, Some(gen))
}

/// A Skipper of `owner` of a generation other than `gen` left its mark: its
/// recovery row, or a notice it took. Without one, no Skipper is known to
/// have run before this one, so this one did not start again: its row is
/// only missing, as after an update from a Skiff that kept none.
pub fn earlier_generation(db: &Connection, owner: &str, gen: i64) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS (SELECT 1 FROM outbox WHERE owner = ?1 AND ((key LIKE 'recovery:%' AND key <> ?2) OR (told_gen IS NOT NULL AND told_gen <> ?3)))",
        params![owner, recovery_key(gen), gen],
        |r| r.get(0),
    )?)
}

/// The recovery notice of `owner`'s Skipper of generation `gen`: `None`
/// when it has none yet, else whether the row still waits.
pub fn recovery(db: &Connection, owner: &str, gen: i64) -> Result<Option<bool>> {
    use rusqlite::OptionalExtension;
    Ok(db
        .query_row("SELECT delivered_at IS NULL AND processed_at IS NULL FROM outbox WHERE owner = ?1 AND key = ?2", params![owner, recovery_key(gen)], |r| r.get(0))
        .optional()?)
}

/// Adds the recovery row of `owner`'s Skipper of generation `gen`, and
/// removes the one of an older generation. `text`: the notice to tell.
/// `None`: nothing was open, or this Skipper did not start again, so the
/// row is there, processed, and tells nothing: it keeps a later step of
/// this generation from a notice, and it is the mark that tells a later
/// generation that it started again.
pub fn add_recovery(db: &mut Connection, owner: &str, gen: i64, text: Option<&str>) -> Result<()> {
    let tx = db.transaction()?;
    tx.execute("DELETE FROM outbox WHERE owner = ?1 AND key LIKE 'recovery:%'", [owner])?;
    match text {
        Some(text) => tx.execute(&format!("INSERT INTO outbox (owner, key, text, at) VALUES (?1, ?2, ?3, {NOW})"), params![owner, recovery_key(gen), text])?,
        None => tx.execute(
            &format!("INSERT INTO outbox (owner, key, text, at, delivered_at, processed_at, told_gen) VALUES (?1, ?2, '', {NOW}, {NOW}, {NOW}, ?3)"),
            params![owner, recovery_key(gen), gen],
        )?,
    };
    tx.commit()?;
    Ok(())
}

/// The notices of `owner` that are not processed, oldest first.
pub fn open_notices(db: &Connection, owner: &str) -> Result<Vec<Notice>> {
    let mut st = db.prepare(
        "SELECT id, text, delivered_at IS NOT NULL, escalated_at IS NOT NULL,
                CAST(strftime('%s', 'now') AS INTEGER) - CAST(strftime('%s', coalesce(delivered_at, at)) AS INTEGER)
         FROM outbox WHERE owner = ?1 AND processed_at IS NULL ORDER BY id",
    )?;
    let it = st.query_map([owner], |r| Ok(Notice { id: r.get(0)?, text: r.get(1)?, delivered: r.get(2)?, escalated: r.get(3)?, age_s: r.get(4)? }))?;
    Ok(it.collect::<rusqlite::Result<_>>()?)
}

/// Each owner with a notice that is not processed, in the order of its
/// oldest one.
pub fn owners(db: &Connection) -> Result<Vec<String>> {
    let mut st = db.prepare("SELECT owner FROM outbox WHERE processed_at IS NULL GROUP BY owner ORDER BY min(id)")?;
    let it = st.query_map([], |r| r.get(0))?;
    Ok(it.collect::<rusqlite::Result<_>>()?)
}

/// `skiff inbox ack`: the Skipper of `owner` acted on the notices `ids`. A
/// fact keeps its row, processed, so it is not told again while it is true;
/// a note goes. Returns the ids that are not open notices of `owner`.
pub fn ack(db: &mut Connection, owner: &str, ids: &[i64]) -> Result<Vec<i64>> {
    let tx = db.transaction()?;
    let mut unknown = Vec::new();
    for id in ids {
        let n = tx.execute("DELETE FROM outbox WHERE id = ?1 AND owner = ?2 AND key IS NULL", params![id, owner])?
            + tx.execute(&format!("UPDATE outbox SET processed_at = {NOW}, escalated_at = NULL, delivered_at = coalesce(delivered_at, {NOW}) WHERE id = ?1 AND owner = ?2 AND processed_at IS NULL"), params![id, owner])?;
        if n == 0 {
            unknown.push(*id);
        }
    }
    tx.commit()?;
    Ok(unknown)
}

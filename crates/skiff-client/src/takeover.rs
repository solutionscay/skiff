//! Admiral's takeover of a project or fleet Skipper (`skiff skipper
//! takeover`). The ledger first, then the daemon, as a fleet Skipper's
//! takeover does (see [`crate::fleet`]): the rows become Admiral's, so the
//! watcher routes their panes' lines to Admiral, and the Skipper session
//! ends at its next idle. A failure after the ledger step leaves a state
//! that the same command repairs.

use std::path::Path;

use anyhow::{bail, Context, Result};
use rusqlite::{params, TransactionBehavior};
use serde::Serialize;
use skiff_core::session::{SessionInfo, SessionState};

use crate::{fleet, ledger, skipper, Client};

/// One open row a takeover moves.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub uid: String,
    /// `task`, `plan` or `handoff`.
    pub kind: String,
    pub state: String,
    /// The full session id of its pane. A plan has none.
    pub pane: Option<String>,
    pub title: String,
}

/// What a takeover of one Skipper moves.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Moved {
    /// The Skipper's scope: a project, or `fleet:<fleet>`.
    pub scope: String,
    /// Its open rows: tasks and hand-offs that are sent, pending or
    /// blocked, and plans that are not closed.
    pub open: Vec<Item>,
    /// How many of its rows are done or closed. They move too.
    pub closed: usize,
    /// The uids of the open hand-offs to it. They close, reported.
    pub handoffs: Vec<String>,
}

impl Moved {
    pub fn is_empty(&self) -> bool {
        self.open.is_empty() && self.closed == 0 && self.handoffs.is_empty()
    }

    /// The panes of the open rows, each once, in row order.
    pub fn panes(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for p in self.open.iter().filter_map(|i| i.pane.as_deref()) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }
}

const OPEN: &str = "((kind IN ('task', 'handoff') AND state IN ('sent', 'pending', 'blocked')) OR (kind = 'plan' AND closed_at IS NULL))";

/// What a takeover of the Skipper of `scope` would move now. Changes nothing.
pub fn moved(file: &Path, scope: &str) -> Result<Moved> {
    let mut m = Moved { scope: scope.to_string(), ..Moved::default() };
    if !file.exists() {
        return Ok(m);
    }
    let db = ledger::open_read(file)?;
    m.open = ledger::rows(&db, &format!("WHERE owner = ?1 AND {OPEN}"), Some(&scope))?
        .iter()
        .map(|r| Item { uid: r.uid.clone(), kind: r.kind.clone(), state: r.state.clone(), pane: r.pane_id.clone(), title: fleet::title_of(r) })
        .collect();
    let all: i64 = db.query_row("SELECT count(*) FROM tasks WHERE owner = ?1", [scope], |r| r.get(0))?;
    m.closed = all as usize - m.open.len();
    m.handoffs = ledger::rows(&db, "WHERE kind = 'handoff' AND project = ?1 AND state != 'done'", Some(&scope))?.into_iter().map(|r| r.uid).collect();
    Ok(m)
}

/// Moves the rows of the Skipper of `scope` to Admiral, in one
/// transaction. Every row it owns, open or closed, takes the owner
/// [`ledger::GRAND`]; state, pane, parent, result path and stamps stay, so
/// a Skipper started later for `scope` has no rows. Each open hand-off to
/// it is done and reported: it has no result to read, and the tasks under
/// it are Admiral's now, which Admiral reports one by one. Its notes go to
/// Admiral; its facts go, and the watcher reads them again for Admiral.
pub fn move_rows(file: &Path, scope: &str) -> Result<()> {
    let mut db = ledger::open_write(file)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";
    tx.execute("UPDATE tasks SET owner = ?2 WHERE owner = ?1", params![scope, ledger::GRAND])?;
    tx.execute(
        &format!("UPDATE tasks SET state = 'done', reported_at = {NOW}, updated_at = {NOW} WHERE kind = 'handoff' AND project = ?1 AND state != 'done'"),
        [scope],
    )?;
    tx.execute_batch(ledger::OUTBOX)?;
    tx.execute("DELETE FROM outbox WHERE owner = ?1 AND key IS NOT NULL", [scope])?;
    tx.execute("UPDATE outbox SET owner = ?2 WHERE owner = ?1", params![scope, ledger::GRAND])?;
    tx.commit()?;
    Ok(())
}

/// How the Skipper session stands after the takeover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    /// No Skipper session ran for the scope.
    None,
    /// It was idle, and ended.
    Now,
    /// It works or waits, and ends at its next idle.
    AtIdle,
}

/// The takeover: Admiral takes the rows of the Skipper of `scope`, then the
/// daemon retires its session `s`, if one runs. Refuses when there is
/// nothing to take.
pub async fn takeover(c: &Client, scope: &str, s: Option<&SessionInfo>) -> Result<(Moved, End)> {
    let file = ledger::path()?;
    let m = moved(&file, scope)?;
    let who = who(scope);
    if s.is_none() && m.is_empty() {
        bail!("the {who} Skipper does not run and owns no rows. Nothing changed");
    }
    if !m.is_empty() {
        move_rows(&file, scope).context("move the rows")?;
    }
    let end = match s {
        None => End::None,
        Some(s) => {
            c.retire(&s.id).await.with_context(|| format!("stop the {who} Skipper"))?;
            if matches!(s.state, SessionState::Idle | SessionState::Done) { End::Now } else { End::AtIdle }
        }
    };
    Ok((m, end))
}

/// The scope as a Skipper's name says it: `web`, or `Harbor fleet`.
pub fn who(scope: &str) -> String {
    match skipper::scope_fleet(scope) {
        Some(f) => format!("{f} fleet"),
        None => scope.to_string(),
    }
}

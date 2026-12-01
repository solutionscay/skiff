//! `session_log@1` (#306): the session state log that this Host's skiffd
//! writes beside its workspace file, read here read-only. One reply reads
//! one snapshot: the sessions, the window by the `transitions_at` index, and
//! each session's state at the window's start. Each query is bounded, and
//! so is the reply: [`SESSION_LOG_MAX`] sessions and transitions together.
//! A cut keeps the newest and says where the rows it holds start.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use skiff_core::session::SessionInfo;
use skiff_host_api::{Error, HostId, HostSessionLog, LogSession, LogTransition, SESSION_LOG_MAX, SESSION_LOG_WORK};

use super::{failed, ledger::{host_row, ledger_unread}};

/// The most sessions one reply holds: the rest of the bound is transitions.
const SESSIONS_MAX: usize = SESSION_LOG_MAX / 4;
/// The most rows the window query reads before the merge: four for each that
/// a reply holds.
const RAW_PER_ROW: usize = 4;

/// The log of this Host's skiffd.
pub(super) fn path() -> PathBuf {
    skiff_core::state::session_log_path()
}

/// The reply for `[from, to]`, with the project of each session from the
/// Host's projects now, and the log's retention. `tasks`: with the ledger's
/// work in the covered window; `all`: the live sessions, for its buckets.
pub(super) fn session_log(host_id: HostId, from: u64, to: u64, min_ms: u64, tasks: bool, all: Option<&[SessionInfo]>) -> Result<HostSessionLog, Error> {
    let projects = skiff_core::project::list().unwrap_or_default();
    let places: Vec<(PathBuf, String)> = projects
        .iter()
        .flat_map(|p| std::iter::once(p.path.clone()).chain(p.worktrees.iter().map(|w| w.path.clone())).map(|path| (path, p.name.clone())))
        .collect();
    let days = skiff_core::config::load().map(|c| c.sessions.log_days()).unwrap_or(skiff_core::config::LOG_DAYS);
    let mut log = read(&path(), host_id, from, to, min_ms, SESSION_LOG_MAX, &|cwd| project_of(&places, cwd))?;
    log.log_days = Some(days);
    if tasks {
        log.tasks = work(log.covered_from.unwrap_or(from), to, all)?;
    }
    Ok(log)
}

/// The ledger's work that overlaps `[from, to]`, as the panel's rows are
/// made. No ledger is none.
fn work(from: u64, to: u64, all: Option<&[SessionInfo]>) -> Result<Option<Vec<skiff_host_api::HostLedgerRow>>, Error> {
    let file = skiff_client::ledger::path().map_err(failed)?;
    if !file.exists() {
        return Ok(None);
    }
    let mut rows = skiff_client::ledger::span(&file, from, to, SESSION_LOG_WORK).map_err(ledger_unread)?;
    skiff_client::ledger::mark_live(&skiff_core::state::socket(), all, &mut rows);
    let sends = skiff_client::ledger::send_counts(&file).map_err(ledger_unread)?;
    Ok(Some(rows.into_iter().map(|r| skiff_host_api::HostLedgerRow { sends: sends.get(&r.uid).copied(), ..host_row(&file, r) }).collect()))
}

/// The project whose folder or worktree holds `cwd`, the deepest one first.
fn project_of(places: &[(PathBuf, String)], cwd: &str) -> Option<String> {
    let cwd = Path::new(cwd);
    places
        .iter()
        .filter(|(path, _)| cwd.starts_with(path))
        .max_by_key(|(path, _)| path.components().count())
        .map(|(_, name)| name.clone())
}

type Project<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Unix ms as SQLite stores it.
fn sql(t: u64) -> i64 {
    t.min(i64::MAX as u64) as i64
}

/// The reply from the log at `file`. No file is an empty log. At most `max`
/// sessions and transitions together. A cut keeps the newest: the reply then
/// says `truncated`, and `covered_from` is where the rows it holds start.
pub(super) fn read(file: &Path, host_id: HostId, from: u64, to: u64, min_ms: u64, max: usize, project: Project) -> Result<HostSessionLog, Error> {
    let empty = HostSessionLog { host_id: host_id.clone(), sessions: Vec::new(), transitions: Vec::new(), truncated: false, covered_from: None, log_days: None, tasks: None };
    if to < from {
        return Err(Error::Invalid { message: format!("the window ends before it starts: {from} to {to}") });
    }
    if !file.is_file() {
        return Ok(empty);
    }
    let mut conn = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(failed)?;
    conn.busy_timeout(std::time::Duration::from_secs(2)).map_err(failed)?;
    // One snapshot for every query, so the sessions and the rows agree.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred).map_err(failed)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(failed)?;
    if version == 0 {
        return Ok(empty);
    }
    let session_max = (max / 4).clamp(1, SESSIONS_MAX);
    // Where the rows the reply holds start: `from`, or later after a cut.
    let mut covered = from;

    // The sessions that overlap the window, the newest end first (open ones
    // before all). Past the bound, the window starts after the first one cut.
    let mut stmt = tx
        .prepare(
            "SELECT id, started_at, ended_at, actor, agent, name, cwd FROM sessions WHERE started_at <= ?2 AND (ended_at IS NULL OR ended_at >= ?1) \
             ORDER BY ended_at IS NULL DESC, ended_at DESC, started_at DESC LIMIT ?3",
        )
        .map_err(failed)?;
    let mut sessions = stmt
        .query_map(params![sql(from), sql(to), (session_max + 1) as i64], |r| {
            Ok(LogSession {
                id: r.get(0)?,
                started_at: r.get::<_, i64>(1)?.max(0) as u64,
                ended_at: r.get::<_, Option<i64>>(2)?.map(|t| t.max(0) as u64),
                actor: r.get(3)?,
                agent: r.get(4)?,
                name: r.get(5)?,
                cwd: r.get(6)?,
                project: None,
            })
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(failed)?;
    drop(stmt);
    if sessions.len() > session_max {
        let cut = sessions.split_off(session_max);
        // More open sessions than the bound: nothing of the window fits.
        covered = covered.max(cut[0].ended_at.map_or(to.saturating_add(1), |e| e.saturating_add(1)));
    }

    // The window, the newest first, at most RAW_PER_ROW rows for each the
    // reply holds. Past it, the window starts after the oldest row read.
    let raw_max = max.saturating_mul(RAW_PER_ROW).max(1);
    let mut stmt = tx
        .prepare("SELECT session, at, state, cause, kind, msg, code FROM transitions WHERE at >= ?1 AND at <= ?2 ORDER BY at DESC, rowid DESC LIMIT ?3")
        .map_err(failed)?;
    let mut window = if covered <= to {
        stmt.query_map(params![sql(covered), sql(to), (raw_max + 1) as i64], transition)
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(failed)?
    } else {
        Vec::new()
    };
    drop(stmt);
    if window.len() > raw_max {
        covered = covered.max(window[raw_max].at.saturating_add(1));
    }
    window.retain(|t| t.at >= covered);
    window.reverse();
    let mut window = merge(window, min_ms, to);
    window.sort_by_key(|t| t.at);

    // Each session is one item and takes at most one row for its state at
    // the start, so the window has the room the sessions leave. A cut moves
    // the start past the newest row it drops.
    let room = max.saturating_sub(2 * sessions.len());
    if window.len() > room {
        let cut = window.len() - room;
        covered = covered.max(window[cut - 1].at.saturating_add(1));
        window.retain(|t| t.at >= covered);
    }
    sessions.retain(|s| s.ended_at.is_none_or(|e| e >= covered));
    sessions.sort_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.id.cmp(&b.id)));

    // Each session's state where the rows start: its last row before.
    let mut prior_stmt = tx
        .prepare("SELECT session, at, state, cause, kind, msg, code FROM transitions WHERE session = ?1 AND at >= ?2 AND at < ?3 ORDER BY at DESC, rowid DESC LIMIT 1")
        .map_err(failed)?;
    let mut prior: Vec<LogTransition> = Vec::new();
    for s in sessions.iter().filter(|s| s.started_at < covered) {
        if let Some(t) = prior_stmt.query_row(params![s.id, sql(s.started_at), sql(covered)], transition).optional().map_err(failed)? {
            prior.push(t);
        }
    }
    drop(prior_stmt);
    drop(tx);
    let sessions: Vec<LogSession> = sessions.into_iter().map(|s| LogSession { project: project(&s.cwd), ..s }).collect();
    prior.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.session.cmp(&b.session)));
    let truncated = covered > from;
    let mut transitions = prior;
    transitions.extend(window);
    Ok(HostSessionLog { host_id, sessions, transitions, truncated, covered_from: truncated.then_some(covered), log_days: None, tasks: None })
}

fn transition(r: &rusqlite::Row) -> rusqlite::Result<LogTransition> {
    Ok(LogTransition {
        session: r.get(0)?,
        at: r.get::<_, i64>(1)?.max(0) as u64,
        state: r.get(2)?,
        cause: r.get(3)?,
        kind: r.get(4)?,
        msg: r.get(5)?,
        code: r.get(6)?,
    })
}

/// How strongly a span shows when spans merge: working over idle.
fn strength(state: &str) -> u8 {
    match state {
        "working" => 2,
        "idle" => 1,
        _ => 0,
    }
}

fn mergeable(state: &str) -> bool {
    strength(state) > 0
}

/// Drops `working` and `idle` spans shorter than `min_ms`: the stronger of
/// the `working` or `idle` spans beside one takes its time. Waits, starts,
/// exits and `shell` rows stay at their times, so a wait keeps its length;
/// a short span between two of them stays too.
fn merge(rows: Vec<LogTransition>, min_ms: u64, to: u64) -> Vec<LogTransition> {
    if min_ms == 0 {
        return rows;
    }
    // Each session's rows in order, by index into `rows`.
    let mut by_session: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, t) in rows.iter().enumerate() {
        by_session.entry(t.session.as_str()).or_default().push(i);
    }
    let mut drop = vec![false; rows.len()];
    let mut moved: HashMap<usize, u64> = HashMap::new();
    for list in by_session.values() {
        let mut prev: Option<usize> = None;
        for (n, &i) in list.iter().enumerate() {
            let t = &rows[i];
            let next = list.get(n + 1).copied();
            let end = next.map_or(to, |j| rows[j].at);
            let short = mergeable(&t.state) && end.saturating_sub(t.at) < min_ms;
            let before = prev.filter(|&p| mergeable(&rows[p].state));
            let after = next.filter(|&j| mergeable(&rows[j].state));
            if !short || (before.is_none() && after.is_none()) {
                prev = Some(i);
                continue;
            }
            drop[i] = true;
            let at = moved.get(&i).copied().unwrap_or(t.at);
            match (before, after) {
                (None, Some(j)) => {
                    moved.insert(j, at);
                }
                (Some(p), Some(j)) if strength(&rows[j].state) > strength(&rows[p].state) => {
                    moved.insert(j, at);
                }
                // The span before runs on over this one.
                _ => {}
            }
        }
    }
    rows.into_iter()
        .enumerate()
        .filter(|(i, _)| !drop[*i])
        .map(|(i, t)| match moved.get(&i) {
            Some(&at) => LogTransition { at, ..t },
            None => t,
        })
        .collect()
}

#[cfg(test)]
mod tests;

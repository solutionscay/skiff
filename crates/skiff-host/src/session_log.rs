//! `session_log@1` (#306): the session state log that this Host's skiffd
//! writes beside its workspace file, read here read-only. One query for the
//! window by the `transitions_at` index, one for each session's state at the
//! window's start, bounded at [`SESSION_LOG_MAX`] transitions.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use skiff_host_api::{Error, HostId, HostSessionLog, LogSession, LogTransition, SESSION_LOG_MAX};

use super::failed;

/// The log of this Host's skiffd.
pub(super) fn path() -> PathBuf {
    skiff_core::state::session_log_path()
}

/// The reply for `[from, to]`, with the project of each session from the
/// Host's projects now, and the log's retention.
pub(super) fn session_log(host_id: HostId, from: u64, to: u64, min_ms: u64) -> Result<HostSessionLog, Error> {
    let projects = skiff_core::project::list().unwrap_or_default();
    let places: Vec<(PathBuf, String)> = projects
        .iter()
        .flat_map(|p| std::iter::once(p.path.clone()).chain(p.worktrees.iter().map(|w| w.path.clone())).map(|path| (path, p.name.clone())))
        .collect();
    let days = skiff_core::config::load().map(|c| c.sessions.log_days()).unwrap_or(skiff_core::config::LOG_DAYS);
    read(&path(), host_id, from, to, min_ms, SESSION_LOG_MAX, &|cwd| project_of(&places, cwd)).map(|log| HostSessionLog { log_days: Some(days), ..log })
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

/// The reply from the log at `file`. No file is an empty log.
pub(super) fn read(file: &Path, host_id: HostId, from: u64, to: u64, min_ms: u64, max: usize, project: Project) -> Result<HostSessionLog, Error> {
    let empty = HostSessionLog { host_id: host_id.clone(), sessions: Vec::new(), transitions: Vec::new(), truncated: false, log_days: None };
    if to < from {
        return Err(Error::Invalid { message: format!("the window ends before it starts: {from} to {to}") });
    }
    if !file.is_file() {
        return Ok(empty);
    }
    let conn = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(failed)?;
    conn.busy_timeout(std::time::Duration::from_secs(2)).map_err(failed)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(failed)?;
    if version == 0 {
        return Ok(empty);
    }
    let (from_i, to_i) = (from.min(i64::MAX as u64) as i64, to.min(i64::MAX as u64) as i64);
    let mut stmt = conn
        .prepare("SELECT id, started_at, ended_at, actor, agent, name, cwd FROM sessions WHERE started_at <= ?2 AND (ended_at IS NULL OR ended_at >= ?1) ORDER BY started_at, id")
        .map_err(failed)?;
    let sessions = stmt
        .query_map(params![from_i, to_i], |r| {
            let cwd: String = r.get(6)?;
            Ok(LogSession {
                id: r.get(0)?,
                started_at: r.get::<_, i64>(1)?.max(0) as u64,
                ended_at: r.get::<_, Option<i64>>(2)?.map(|t| t.max(0) as u64),
                actor: r.get(3)?,
                agent: r.get(4)?,
                name: r.get(5)?,
                project: None,
                cwd,
            })
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(failed)?;
    let sessions: Vec<LogSession> = sessions.into_iter().map(|s| LogSession { project: project(&s.cwd), ..s }).collect();

    let mut prior_stmt = conn
        .prepare("SELECT session, at, state, cause, kind, msg, code FROM transitions WHERE session = ?1 AND at >= ?2 AND at < ?3 ORDER BY at DESC, rowid DESC LIMIT 1")
        .map_err(failed)?;
    let mut prior: HashMap<String, LogTransition> = HashMap::new();
    for s in sessions.iter().filter(|s| s.started_at < from) {
        if let Some(t) = prior_stmt.query_row(params![s.id, s.started_at as i64, from_i], transition).optional().map_err(failed)? {
            prior.insert(s.id.clone(), t);
        }
    }

    let mut stmt = conn
        .prepare("SELECT session, at, state, cause, kind, msg, code FROM transitions WHERE at >= ?1 AND at <= ?2 ORDER BY at, rowid")
        .map_err(failed)?;
    let window = stmt
        .query_map(params![from_i, to_i], transition)
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(failed)?;
    let mut window = merge(window, min_ms, to);

    // The bound keeps the newest rows. A cut row becomes its session's
    // state at the start of what stays.
    let mut truncated = false;
    let room = max.saturating_sub(prior.len().min(max));
    if window.len() > room {
        truncated = true;
        let cut = window.len() - room;
        for t in window.drain(..cut) {
            prior.insert(t.session.clone(), t);
        }
        if prior.len() + window.len() > max {
            let mut p: Vec<LogTransition> = prior.into_values().collect();
            p.sort_by_key(|t| std::cmp::Reverse(t.at));
            p.truncate(max.saturating_sub(window.len()));
            prior = p.into_iter().map(|t| (t.session.clone(), t)).collect();
        }
    }
    let mut transitions: Vec<LogTransition> = prior.into_values().collect();
    transitions.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.session.cmp(&b.session)));
    transitions.extend(window);
    Ok(HostSessionLog { host_id, sessions, transitions, truncated, log_days: None })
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

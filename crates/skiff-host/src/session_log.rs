//! `session_log@1` (#306): the session state log that this Host's skiffd
//! writes beside its workspace file, read here read-only. One reply reads
//! one snapshot: the sessions, the window by the `transitions_at` index, and
//! each session's state at the window's start. Each query is bounded, and
//! so is the reply: [`SESSION_LOG_MAX`] sessions and transitions together,
//! and [`STATE_BYTES`] of them encoded. A cut keeps the newest and says
//! where the rows it holds start. The ledger's work, when asked, fits in the
//! room the state leaves; it is cut first, and a ledger that cannot be read
//! leaves it out. The state log always comes.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde::Serialize;
use skiff_core::session::SessionInfo;
use skiff_host_api::{Error, HostId, HostLedgerRow, HostSessionLog, LogSession, LogTransition, TaskChange, SESSION_LOG_MAX, SESSION_LOG_WORK};

use super::{failed, ledger::host_rows, transport::MAX_FRAME};

/// The most sessions one reply holds: the rest of the bound is transitions.
const SESSIONS_MAX: usize = SESSION_LOG_MAX / 4;
/// The most rows the window query reads before the merge: four for each that
/// a reply holds.
const RAW_PER_ROW: usize = 4;
/// The most bytes of one reply, encoded: three quarters of a frame, so the
/// envelope fits.
const REPLY_BYTES: usize = MAX_FRAME / 4 * 3;
/// The most bytes of the state log in one reply: sessions and transitions.
pub(super) const STATE_BYTES: usize = MAX_FRAME / 2;

/// The log of this Host's skiffd.
pub(super) fn path() -> PathBuf {
    skiff_core::state::session_log_path()
}

/// The reply for `[from, to]`, with the project of each session from the
/// Host's projects now, and the log's retention. `tasks`: with the ledger's
/// work in the covered window, in the room the state leaves; `all`: the
/// live sessions, for its buckets.
pub(super) fn session_log(host_id: HostId, from: u64, to: u64, min_ms: u64, tasks: bool, all: Option<&[SessionInfo]>) -> Result<HostSessionLog, Error> {
    let projects = skiff_core::project::list().unwrap_or_default();
    let places: Vec<(PathBuf, String)> = projects
        .iter()
        .flat_map(|p| std::iter::once(p.path.clone()).chain(p.worktrees.iter().map(|w| w.path.clone())).map(|path| (path, p.name.clone())))
        .collect();
    let days = skiff_core::config::load().map(|c| c.sessions.log_days()).unwrap_or(skiff_core::config::LOG_DAYS);
    let mut log = read(&path(), host_id, from, to, min_ms, SESSION_LOG_MAX, STATE_BYTES, &|cwd| project_of(&places, cwd))?;
    log.log_days = Some(days);
    if tasks {
        let rows = work(log.covered_from.unwrap_or(from), to, all);
        attach_work(&mut log, rows, REPLY_BYTES);
    }
    Ok(log)
}

/// How long the read of the event log may take. Without it the rows come
/// with no changes.
const CHANGES_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
/// The most pages of events one reply reads.
const CHANGES_PAGES: usize = 40;

/// The state changes of one page's events, by row: an event that gives the
/// row another state than it had. A row has changes only when the log holds
/// its first write: its history is whole then, and no state is a guess.
pub(super) fn changes_of(events: &[skiff_core::events::LogEvent], into: &mut HashMap<String, Vec<TaskChange>>) {
    for e in events.iter().filter(|e| e.kind == skiff_core::events::TASK_CHANGED) {
        let (Some(uid), Some(state)) = (e.task.as_deref(), e.data["after"]["state"].as_str()) else { continue };
        let before = &e.data["before"];
        if before.is_null() {
            into.insert(uid.to_string(), vec![TaskChange { at: e.at, state: state.to_string() }]);
        } else if before["state"].as_str() != Some(state) {
            if let Some(list) = into.get_mut(uid) {
                list.push(TaskChange { at: e.at, state: state.to_string() });
            }
        }
    }
}

/// Adds to each row of `log.tasks` its state changes from the Host's event
/// log, and says from when the log keeps them. Without an event log (an
/// older skiffd), or when it does not answer or the reply has no room, the
/// rows stay as they are: the work never fails for its history.
pub(super) async fn attach_changes(log: &mut HostSessionLog) {
    let Some(rows) = log.tasks.as_ref().filter(|r| !r.is_empty()) else { return };
    let uids: Vec<String> = rows.iter().map(|r| r.uid.clone()).collect();
    let read = async {
        let client = skiff_client::Client::connect(&skiff_core::state::socket()).await?;
        if !client.has_events().await? {
            return Ok(None);
        }
        let mut changes: HashMap<String, Vec<TaskChange>> = HashMap::new();
        let mut after = 0;
        for _ in 0..CHANGES_PAGES {
            let page = client.events_read(after, None, uids.clone()).await?;
            let from = page.oldest_at;
            changes_of(&page.events, &mut changes);
            match page.events.last() {
                Some(last) => after = last.seq,
                None => return Ok(Some((changes, from))),
            }
        }
        // More events than one reply reads: the history is not whole.
        anyhow::Ok(None)
    };
    let Ok(Ok(Some((mut changes, from)))) = tokio::time::timeout(CHANGES_TIMEOUT, read).await else { return };
    if from == 0 {
        return;
    }
    let before = size(log);
    let added: usize = changes.values().map(|c| size(c)).sum();
    if before + added > REPLY_BYTES {
        return;
    }
    if let Some(rows) = log.tasks.as_mut() {
        for r in rows {
            r.changes = changes.remove(&r.uid).unwrap_or_default();
        }
    }
    log.changes_from = Some(from);
}

/// Puts the work in the room the state log leaves under `reply` bytes, cut
/// to whole work heads. A ledger that could not be read leaves it out: the
/// state log never fails for the work.
pub(super) fn attach_work(log: &mut HostSessionLog, work: Result<Option<Vec<HostLedgerRow>>, Error>, reply: usize) {
    match work {
        Ok(Some(rows)) => {
            let room = reply.saturating_sub(size(log));
            let (rows, cut) = fit_work(rows, room, SESSION_LOG_WORK as usize);
            log.tasks = Some(rows);
            log.tasks_truncated = cut;
        }
        Ok(None) => {}
        Err(e) => eprintln!("session log: the ledger's work was not read: {e}"),
    }
}

/// The ledger's work that overlaps `[from, to]`, one head more than a reply
/// holds, so a cut shows. No ledger is none.
fn work(from: u64, to: u64, all: Option<&[SessionInfo]>) -> Result<Option<Vec<HostLedgerRow>>, Error> {
    let file = skiff_client::ledger::path().map_err(failed)?;
    if !file.exists() {
        return Ok(None);
    }
    let rows = skiff_client::ledger::span(&file, from, to, SESSION_LOG_WORK + 1).map_err(super::ledger::ledger_unread)?;
    host_rows(&file, rows, all).map(Some)
}

/// The encoded size of `v` in bytes.
fn size(v: &impl Serialize) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX / 4, |b| b.len())
}

/// The work that fits: whole work heads with their rows, the newest send
/// first, at most `heads` heads and `room` bytes. `true`: work was cut.
pub(super) fn fit_work(rows: Vec<HostLedgerRow>, room: usize, heads: usize) -> (Vec<HostLedgerRow>, bool) {
    let parent: HashMap<&str, Option<&str>> = rows.iter().map(|r| (r.uid.as_str(), r.parent.as_deref())).collect();
    // A row's head: two steps up at most, as the ledger reads it.
    let head = |uid: &str| -> String {
        let mut at = uid;
        for _ in 0..2 {
            match parent.get(at).copied().flatten() {
                Some(p) if parent.contains_key(p) => at = p,
                _ => break,
            }
        }
        at.to_string()
    };
    let heads_of: Vec<String> = rows.iter().map(|r| head(&r.uid)).collect();
    let mut groups: HashMap<String, (String, usize)> = HashMap::new();
    for (r, h) in rows.iter().zip(&heads_of) {
        let g = groups.entry(h.clone()).or_insert_with(|| (String::new(), 0));
        if &r.uid == h {
            g.0 = r.sent_at.clone();
        }
        g.1 += size(r) + 1;
    }
    let mut order: Vec<(&String, &(String, usize))> = groups.iter().collect();
    order.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| b.0.cmp(a.0)));
    let mut keep: HashSet<&str> = HashSet::new();
    let mut used = 2;
    for (h, (_, bytes)) in &order {
        if keep.len() >= heads || used + bytes > room {
            break;
        }
        used += bytes;
        keep.insert(h.as_str());
    }
    let cut = keep.len() < order.len();
    let rows = rows.into_iter().zip(heads_of).filter(|(_, h)| keep.contains(h.as_str())).map(|(r, _)| r).collect();
    (rows, cut)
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

/// Each session's state at `covered`: its last row before it.
fn priors(tx: &Transaction, sessions: &[LogSession], covered: u64) -> Result<Vec<LogTransition>, Error> {
    let mut stmt = tx
        .prepare("SELECT session, at, state, cause, kind, msg, code FROM transitions WHERE session = ?1 AND at >= ?2 AND at < ?3 ORDER BY at DESC, rowid DESC LIMIT 1")
        .map_err(failed)?;
    let mut out = Vec::new();
    for s in sessions.iter().filter(|s| s.started_at < covered) {
        if let Some(t) = stmt.query_row(params![s.id, sql(s.started_at), sql(covered)], transition).optional().map_err(failed)? {
            out.push(t);
        }
    }
    Ok(out)
}

/// Drops the oldest rows of `window` (sorted by time), one group of rows at
/// one time after another, while `drop` takes the group (its index range),
/// and returns the new start past the newest row dropped.
fn cut_oldest(window: &mut Vec<LogTransition>, covered: u64, mut drop: impl FnMut(std::ops::Range<usize>) -> bool) -> u64 {
    let mut k = 0;
    while k < window.len() {
        let at = window[k].at;
        let mut j = k;
        while j < window.len() && window[j].at == at {
            j += 1;
        }
        if !drop(k..j) {
            break;
        }
        k = j;
    }
    if k == 0 {
        return covered;
    }
    let next = window[k - 1].at.saturating_add(1).max(covered);
    window.drain(..k);
    next
}

/// The reply from the log at `file`. No file is an empty log. At most `max`
/// sessions and transitions together, and `bytes` of them encoded. A cut
/// keeps the newest: the reply then says `truncated`, and `covered_from` is
/// where the rows it holds start.
#[allow(clippy::too_many_arguments)]
pub(super) fn read(file: &Path, host_id: HostId, from: u64, to: u64, min_ms: u64, max: usize, bytes: usize, project: Project) -> Result<HostSessionLog, Error> {
    let empty = HostSessionLog {
        host_id: host_id.clone(),
        sessions: Vec::new(),
        transitions: Vec::new(),
        truncated: false,
        covered_from: None,
        log_days: None,
        tasks: None,
        tasks_truncated: false,
        changes_from: None,
    };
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
    // before all), within their count and a quarter of the bytes. Past the
    // bound, the window starts after the first one cut.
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
    // Each session with its project now, so the bytes count what goes out.
    for s in &mut sessions {
        s.project = project(&s.cwd);
    }
    let mut used = 0;
    let fit = sessions.iter().take(session_max).take_while(|s| {
        used += size(s) + 1;
        used <= bytes / 4
    });
    let n = fit.count();
    if sessions.len() > n {
        let cut = sessions.split_off(n);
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
    // the start, so the window has the room the sessions leave.
    let room = max.saturating_sub(2 * sessions.len());
    let len = window.len();
    covered = cut_oldest(&mut window, covered, |g| len - g.start > room);
    sessions.retain(|s| s.ended_at.is_none_or(|e| e >= covered));

    // Then the bytes of the reply as it goes out: the window gives up its
    // oldest rows until the sessions, their states at the start and the
    // window fit. Each pass drops at least one group, so it ends.
    let mut prior = priors(&tx, &sessions, covered)?;
    let mut sizes: Vec<usize> = window.iter().map(|t| size(t) + 1).collect();
    let mut window_bytes: usize = sizes.iter().sum();
    loop {
        let fixed = size(&sessions) + size(&prior);
        let mut total = window_bytes + fixed;
        if total <= bytes || window.is_empty() {
            break;
        }
        let before = window.len();
        covered = cut_oldest(&mut window, covered, |g| {
            let over = total > bytes;
            if over {
                total -= sizes[g].iter().sum::<usize>();
            }
            over
        });
        let dropped = before - window.len();
        if dropped > 0 {
            window_bytes -= sizes.drain(..dropped).sum::<usize>();
        }
        sessions.retain(|s| s.ended_at.is_none_or(|e| e >= covered));
        prior = priors(&tx, &sessions, covered)?;
    }
    drop(tx);
    sessions.sort_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.id.cmp(&b.id)));
    prior.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.session.cmp(&b.session)));
    let truncated = covered > from;
    let mut transitions = prior;
    transitions.extend(window);
    Ok(HostSessionLog { host_id, sessions, transitions, truncated, covered_from: truncated.then_some(covered), log_days: None, tasks: None, tasks_truncated: false, changes_from: None })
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

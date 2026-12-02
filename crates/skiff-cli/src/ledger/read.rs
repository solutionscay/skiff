//! The read side: the queries, liveness, the work hierarchy, the list views and the table rendering.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use skiff_client::Client;
use skiff_client::ledger::{add_note, auto_close, stored, handoffs_with_tasks, heads, holds_open, rows, session_closed, session_of, untold_note, OUTBOX, OPEN, OUTCOMES, WORKING};
use skiff_core::session::{SessionInfo, SessionState};

use crate::clock::clock;
use crate::{print, resolve};

use super::{path, Row, GRAND, NOW};

const STATES: [&str; 4] = ["sent", "pending", "blocked", "done"];

/// The open tasks (state sent, pending or blocked), oldest first. Plans are
/// left out. This is the read path for other commands, such as `skiff
/// watch`. No `ledger.db` yet gives an empty list, and makes no file.
pub fn open_tasks() -> Result<Vec<Row>> {
    open_tasks_at(&path()?)
}

pub(super) fn open_tasks_at(file: &Path) -> Result<Vec<Row>> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let db = super::open_at(file)?;
    rows(&db, "WHERE kind IN ('task', 'handoff') AND state IN ('sent', 'pending', 'blocked')", None)
}

/// The done tasks of `owner` the person was not told of yet. A flushed one
/// needs no report. `skiff watch` names the count at its start. No `ledger.db` yet gives 0, and makes no file.
pub fn unreported(owner: &str) -> Result<usize> {
    unreported_at(&path()?, owner)
}

pub(super) fn unreported_at(file: &Path, owner: &str) -> Result<usize> {
    if !file.exists() {
        return Ok(0);
    }
    let db = super::open_at(file)?;
    let n: i64 = db.query_row(
        "SELECT count(*) FROM tasks WHERE kind IN ('task', 'handoff') AND state = 'done' AND reported_at IS NULL AND flushed_at IS NULL AND owner = ?1",
        [owner],
        |r| r.get(0),
    )?;
    Ok(usize::try_from(n).unwrap_or(0))
}

/// The one rule for a closed session (see [`session_closed`]), for each row on
/// `here`. `all` must be a full list from `here`'s daemon. A row on another
/// socket is left alone: its session cannot be checked from here. A pane
/// restored under the old id is a live session, so an interrupted task stays,
/// until that session closes too.
///
/// An open row becomes `done`, `unobserved`, never `succeeded`, and takes
/// `gone_at`. It stays not reported: [`auto_close`] or the person's report
/// stamps it. A done row not yet reported takes the stamp now. If it ended
/// badly it leaves the note, and a done hand-off always does: the person should
/// read it. A done hand-off with tasks is left out: it follows its tasks.
/// Returns the rows that were open.
pub(super) fn close_gone_in(db: &mut Connection, here: &Path, all: &[SessionInfo]) -> Result<Vec<Row>> {
    db.execute_batch(OUTBOX)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let every = rows(&tx, "", None)?;
    let head = heads(&every);
    let with_tasks = handoffs_with_tasks(&every);
    let shut: HashSet<&str> = every.iter().filter(|r| r.closed_at.is_some()).map(|r| r.uid.as_str()).collect();
    let mut out = Vec::new();
    for r in every.iter().filter(|r| !r.is_plan() && r.socket_other_than(here).is_none() && r.pane_id.as_deref().is_some_and(|p| session_closed(all, p))) {
        if r.state != "done" {
            let n = tx.execute(&format!("UPDATE tasks SET state = 'done', outcome = 'unobserved', gone_at = {NOW}, updated_at = {NOW} WHERE id = ?1 AND state = ?2"), params![r.id, r.state])?;
            if n == 1 {
                out.push(one(&tx, &r.uid)?);
            }
        } else if !r.settled() && !shut.contains(head[&r.uid].as_str()) && !with_tasks.contains(r.uid.as_str()) {
            tx.execute(&format!("UPDATE tasks SET reported_at = {NOW} WHERE id = ?1"), [r.id])?;
            if r.ended_badly() || r.is_handoff() {
                add_note(&tx, &untold_note(r, &[r]))?;
            }
        }
    }
    tx.commit()?;
    Ok(out)
}

/// What one sweep did: the rows skiff set done, and the work it closed.
#[derive(Default)]
pub struct Swept {
    pub gone: Vec<Row>,
    pub closed: Vec<Row>,
}

/// [`close_gone_in`], then [`auto_close`]: a task whose session closed closes
/// its work when nothing else holds it.
fn sweep_in(db: &mut Connection, here: &Path, all: &[SessionInfo]) -> Result<Swept> {
    let gone = close_gone_in(db, here, all)?;
    let closed = auto_close(db)?;
    Ok(Swept { gone, closed })
}

/// The sweep for `skiff watch`, which runs it only when the list is full. No `ledger.db` yet does nothing, and makes no file.
pub fn close_gone(here: &Path, all: &[SessionInfo]) -> Result<Swept> {
    let file = path()?;
    if !file.exists() {
        return Ok(Swept::default());
    }
    sweep_in(&mut super::open_at(&file)?, here, all)
}

/// The sweep for `ledger ls` and `show`, with [`full_list`]. It says what it
/// did. With no full list, no session is closed.
pub(super) fn sweep(db: &mut Connection, here: &Path, all: Option<&[SessionInfo]>) -> Result<()> {
    let Some(all) = all else { return Ok(()) };
    let s = sweep_in(db, here, all)?;
    for r in s.gone {
        eprintln!("skiff: task {} is done: its pane {} is gone", r.uid, print::short_id(r.pane_id.as_deref().unwrap_or("")));
    }
    for r in s.closed {
        eprintln!("skiff: closed {} {}: every task in it is closed", r.kind, r.uid);
    }
    Ok(())
}

/// The tasks skiff set done because their sessions closed, not yet reported
/// and not flushed.
/// No `ledger.db` yet gives none, and makes no file.
pub fn gone_unreported() -> Result<Vec<Row>> {
    let file = path()?;
    if !file.exists() {
        return Ok(Vec::new());
    }
    rows(&super::open_at(&file)?, "WHERE kind IN ('task', 'handoff') AND state = 'done' AND gone_at IS NOT NULL AND reported_at IS NULL AND flushed_at IS NULL", None)
}

/// The tasks of each plan that is not closed, in any state, oldest first.
/// `skiff watch` holds a plan task's idle line until every one of them
/// ended. No `ledger.db` yet gives none, and makes no file.
pub fn plan_tasks() -> Result<Vec<Row>> {
    let file = path()?;
    if !file.exists() {
        return Ok(Vec::new());
    }
    rows(
        &super::open_at(&file)?,
        "WHERE kind IN ('task', 'handoff') AND parent IN (SELECT uid FROM tasks WHERE kind = 'plan' AND closed_at IS NULL)",
        None,
    )
}

/// The hand-offs a project Skipper set done, not yet reported and not flushed: the grand
/// Skipper's watcher tells it each once. No `ledger.db` yet gives none.
pub fn handed_back() -> Result<Vec<Row>> {
    let file = path()?;
    if !file.exists() {
        return Ok(Vec::new());
    }
    rows(&super::open_at(&file)?, "WHERE kind = 'handoff' AND state = 'done' AND gone_at IS NULL AND reported_at IS NULL AND flushed_at IS NULL", None)
}

/// An open hand-off whose tasks all ended, and how they ended: each outcome
/// with its count, in the order of [`OUTCOMES`], then the done tasks with no
/// outcome.
#[derive(Clone)]
pub struct Ready {
    pub row: Row,
    pub outcomes: Vec<(&'static str, usize)>,
}

impl Ready {
    /// The outcomes as one phrase: "2 succeeded, 1 failed".
    pub fn ended(&self) -> String {
        self.outcomes.iter().map(|(o, n)| format!("{n} {o}")).collect::<Vec<_>>().join(", ")
    }
}

/// The open hand-offs with at least one task, every task done (tasks in a
/// plan under the hand-off count; a plan row's own state does not): the project
/// or fleet Skipper has only to report them. Each task has an outcome, or
/// none when it was set done before outcomes. `skiff watch` tells that
/// Skipper once. No `ledger.db` yet gives none.
pub fn handoffs_ready() -> Result<Vec<Ready>> {
    let file = path()?;
    if !file.exists() {
        return Ok(Vec::new());
    }
    handoffs_ready_in(&super::open_at(&file)?)
}

const UNDER: &str = "t.kind = 'task' AND (t.parent = tasks.uid OR t.parent IN (SELECT p.uid FROM tasks p WHERE p.kind = 'plan' AND p.parent = tasks.uid))";

pub(super) fn handoffs_ready_in(db: &Connection) -> Result<Vec<Ready>> {
    let ready = rows(
        db,
        &format!(
            "WHERE kind = 'handoff' AND state IN ('sent', 'pending', 'blocked') AND gone_at IS NULL
             AND EXISTS (SELECT 1 FROM tasks t WHERE {UNDER})
             AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.state <> 'done' AND {UNDER})"
        ),
        None,
    )?;
    let count = format!("SELECT t.outcome, count(*) FROM tasks t, tasks WHERE tasks.uid = ?1 AND {UNDER} GROUP BY t.outcome");
    let mut st = db.prepare(&count)?;
    ready
        .into_iter()
        .map(|row| {
            let n: Vec<(Option<String>, usize)> = st.query_map([&row.uid], |r| Ok((r.get(0)?, usize::try_from(r.get::<_, i64>(1)?).unwrap_or(0))))?.collect::<rusqlite::Result<_>>()?;
            let of = |o: Option<&str>| n.iter().find(|(k, _)| k.as_deref() == o).map_or(0, |(_, c)| *c);
            let mut outcomes: Vec<(&'static str, usize)> = OUTCOMES.iter().map(|o| (*o, of(Some(o)))).collect();
            outcomes.push(("with no outcome", n.iter().filter(|(k, _)| k.as_deref().is_none_or(|k| !OUTCOMES.contains(&k))).map(|(_, c)| c).sum()));
            outcomes.retain(|(_, c)| *c > 0);
            Ok(Ready { row, outcomes })
        })
        .collect()
}

pub(super) fn state(s: &str) -> Result<&str> {
    match STATES.iter().find(|x| **x == s) {
        Some(x) => Ok(x),
        None => bail!("unknown state {s:?}. Use one of: {}", STATES.join(", ")),
    }
}

/// The live sessions, when the daemon answers.
pub(super) async fn live(socket: &Path) -> Option<Vec<SessionInfo>> {
    let c = Client::connect(socket).await.ok()?;
    c.list_sessions().await.ok()
}

/// The live sessions for a reader that takes a missing session as closed. With
/// no answer, or when the daemon says a missing session means nothing (see
/// [`skiff_client::SessionList::gap`]), says so and gives none. Every ledger read
/// that shows or closes a task by its session comes through here.
pub(super) async fn full_list(socket: &Path) -> Option<Vec<SessionInfo>> {
    let c = Client::connect(socket).await.ok()?;
    let list = c.session_list().await.ok()?;
    if let Some(why) = list.gap() {
        eprintln!("skiff: {why}");
        return None;
    }
    Some(list.sessions)
}

/// A pane as other commands take it, checked against the live sessions.
pub(super) async fn pane(socket: &Path, arg: &str) -> Result<SessionInfo> {
    let c = crate::connect(socket).await?;
    let all = c.list_sessions().await?;
    resolve::session(&all, arg).cloned()
}

/// The project whose folder holds the pane's folder, else the folder's name.
pub(super) fn project_of(s: &SessionInfo) -> String {
    let cfg = skiff_core::config::load().ok();
    cfg.iter()
        .flat_map(|c| &c.projects)
        .filter(|p| s.cwd.starts_with(&p.path))
        .max_by_key(|p| p.path.components().count())
        .map(|p| p.name.clone())
        .unwrap_or_else(|| s.cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

/// The row `arg` names: its id (digits only) or its uid.
pub(super) fn one(db: &Connection, arg: &str) -> Result<Row> {
    let found = if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit()) {
        rows(db, "WHERE id = ?1", Some(&arg.parse::<i64>().context("id out of range")?))?
    } else {
        rows(db, "WHERE uid = ?1", Some(&arg.to_ascii_lowercase()))?
    };
    found.into_iter().next().with_context(|| format!("no ledger row {arg}"))
}

/// The work head `arg` names: a plan, or a task or hand-off with no plan.
pub(super) fn head(db: &Connection, arg: &str) -> Result<Row> {
    let r = one(db, arg)?;
    if let Some(p) = &r.parent {
        let above = one(db, p).map(|p| p.kind).unwrap_or_else(|_| "plan".into());
        bail!("{} {} is in {above} {p}. Name the {above}. Nothing changed", r.kind, r.uid);
    }
    Ok(r)
}

/// The row `--parent arg` adds under, without a change: the hand-off or
/// plan `arg` names or holds a task of, else the lone task a new plan wraps.
pub(super) fn container(db: &Connection, arg: &str) -> Result<Row> {
    let r = one(db, arg)?;
    match &r.parent {
        Some(p) if !r.is_handoff() => one(db, p),
        _ => Ok(r),
    }
}

/// The work head above `r`: the row at the top of its parents.
pub(super) fn top(db: &Connection, r: &Row) -> Result<Row> {
    let mut at = r.clone();
    for _ in 0..4 {
        match &at.parent {
            Some(p) => at = one(db, p)?,
            None => break,
        }
    }
    Ok(at)
}

/// The rows under `r`, its hand-offs' tasks included.
pub(super) fn under(db: &Connection, r: &Row) -> Result<Vec<Row>> {
    let mut out = rows(db, "WHERE parent = ?1", Some(&r.uid))?;
    let handoffs: Vec<String> = out.iter().filter(|t| t.is_handoff()).map(|t| t.uid.clone()).collect();
    for h in handoffs {
        out.extend(rows(db, "WHERE parent = ?1", Some(&h))?);
    }
    Ok(out)
}

/// The row a task joins with `--parent arg`: a hand-off `arg` names or holds
/// a task of, the plan `arg` names or holds a task of, or a new plan that
/// wraps the task with no plan `arg` names. The new plan takes the task's
/// text, title, project, ref, type, send time, owner and close stamp. Closed
/// work opens again: the task is new work in it. Run it in a transaction.
pub(super) fn join(db: &Connection, file: &Path, arg: &str) -> Result<Row> {
    let r = one(db, arg)?;
    let r = match &r.parent {
        Some(p) if !r.is_handoff() => one(db, p)?,
        _ => r,
    };
    if r.is_plan() || r.is_handoff() {
        db.execute("UPDATE tasks SET closed_at = NULL WHERE id = ?1", [top(db, &r)?.id])?;
        return one(db, &r.uid);
    }
    wrap(db, file, &r)
}

/// The plan a new hand-off joins with `--parent arg`: the plan `arg` names or
/// holds a row of, or, for a hand-off with no plan (`arg` or the hand-off
/// above it), a new plan that wraps it, as [`join`] wraps a lone task. A
/// hand-off never goes under a hand-off. Run it in a transaction.
pub(super) fn join_handoff(db: &Connection, file: &Path, arg: &str) -> Result<Row> {
    let r = one(db, arg)?;
    let r = match &r.parent {
        Some(p) if !r.is_handoff() => one(db, p)?,
        _ => r,
    };
    match (r.is_handoff(), r.parent.as_deref()) {
        (true, Some(plan)) => join(db, file, plan),
        (true, None) => {
            db.execute("UPDATE tasks SET closed_at = NULL WHERE id = ?1", [r.id])?;
            wrap(db, file, &one(db, &r.uid)?)
        }
        (false, _) => join(db, file, &r.uid),
    }
}

/// A new plan that wraps the lone row `r`: it takes `r`'s text, title,
/// project, ref, type, send time and owner, and `r` moves under it. Run it in a transaction.
fn wrap(db: &Connection, file: &Path, r: &Row) -> Result<Row> {
    let uid = super::new_uid(db)?;
    // The new plan gets its own folder. The task's folder stays where it is.
    let dir = super::work_folder(&super::results_dir(file, &r.owner), &uid, super::label(r.title.as_deref(), &r.task), None);
    super::make_work_folder(&dir)?;
    let result = super::result_in(&dir, true).display().to_string();
    db.execute(
        &format!(
            "INSERT INTO tasks (uid, kind, project, task, sent_at, state, result_path, ref, updated_at, type, title, owner, work_dir)
             VALUES (?1, 'plan', ?2, ?3, ?4, 'sent', ?5, ?6, {NOW}, ?7, ?8, ?9, ?10)"
        ),
        params![uid, r.project, r.task, r.sent_at, stored(file.parent(), &result), r.reference, r.task_type, r.title, r.owner, stored(file.parent(), &dir.display().to_string())],
    )?;
    db.execute(&format!("UPDATE tasks SET parent = ?2, closed_at = NULL, updated_at = {NOW} WHERE id = ?1"), params![r.id, uid])?;
    one(db, &uid)
}

/// Which rows `ls` lists.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum View {
    /// The work that is not closed.
    Open,
    /// Only closed work.
    Closed,
    All,
    /// Only the done tasks the person was not told of and did not flush,
    /// under their plans.
    Unreported,
}

/// Keeps the rows in `view`. A work's rows go together: a task in a plan is
/// closed with its plan.
pub(super) fn keep(rows: &mut Vec<Row>, view: View) {
    use std::collections::HashSet;
    let head = heads(rows);
    let closed: HashSet<String> = rows.iter().filter(|r| r.closed_at.is_some()).map(|r| r.uid.clone()).collect();
    let untold = |r: &Row| !r.is_plan() && r.state == "done" && r.reported_at.is_none() && r.flushed_at.is_none();
    let plans: HashSet<String> = rows.iter().filter(|r| untold(r)).filter_map(|r| r.parent.clone()).collect();
    rows.retain(|r| match view {
        View::Open => !closed.contains(&head[&r.uid]),
        View::Closed => closed.contains(&head[&r.uid]),
        View::All => true,
        View::Unreported => untold(r) || plans.contains(&r.uid),
    });
}

/// One row `ledger stale` lists, and why.
pub(super) struct Stale {
    /// The uid of the row's work head.
    pub(super) work: String,
    pub(super) row: Row,
    /// The name of the row's live session, so the person can close it.
    pub(super) session: Option<String>,
    /// The work's last change.
    pub(super) changed: String,
    pub(super) why: String,
}

/// The state of a row's session, in words, with its name. `all`: the sessions,
/// when the daemon answered.
fn session_word(r: &Row, all: Option<&[SessionInfo]>) -> String {
    let Some(all) = all else { return "session not checked: no full session list".into() };
    if r.elsewhere {
        return "session on another daemon".into();
    }
    let Some(s) = r.pane_id.as_deref().and_then(|p| session_of(all, p)) else { return "session closed: it closes at the next ledger ls or watcher step".into() };
    let name = resolve::display_name(s);
    match s.state {
        SessionState::Done => format!("session {name} exited: it closes at the next ledger ls or watcher step"),
        _ if r.interrupted == Some(true) => format!("session {name} restarted"),
        SessionState::Working => format!("session {name} working"),
        SessionState::Waiting => format!("session {name} waiting"),
        SessionState::Idle => format!("session {name} idle: close it to close the task"),
    }
}

/// Why the row `r`, which holds its work open, does. `tasks`: a hand-off has tasks.
fn stale_why(r: &Row, tasks: bool, all: Option<&[SessionInfo]>) -> String {
    let session = session_word(r, all);
    match (r.is_handoff(), r.state.as_str()) {
        (true, st) if tasks => format!("hand-off {st}, its Skipper did not report it; {session}"),
        (true, "done") => format!("hand-off done, not reported, not flushed, no tasks under it; {session}"),
        (true, st) => format!("hand-off {st}, no tasks under it; {session}"),
        (_, "done") => format!("done, not reported, not flushed; {session}"),
        (_, "pending") => format!("pending: not delivered; {session}"),
        (_, st) => format!("{st}: no result recorded; {session}"),
    }
}

/// What holds open work that had no change since `cutoff`: each row
/// [`holds_open`] names, with why. `rows` come from [`mark_live`], which gives
/// no row a new state, and this writes nothing. A work item with a working
/// session is in use, and is left out. That counts a task's session, and a
/// hand-off's only when it has no tasks: else its session is the Skipper, which
/// stays up. Work no row holds lists its head: `reopened_at` holds it, or the
/// next write closes it.
pub(super) fn stale(rows: &[Row], held: &HashSet<String>, all: Option<&[SessionInfo]>, cutoff: &str) -> Vec<Stale> {
    let head = heads(rows);
    let with_tasks = handoffs_with_tasks(rows);
    let working = |r: &Row| {
        let s = r.pane_id.as_deref().and_then(|p| all.and_then(|all| session_of(all, p)));
        !r.elsewhere && s.is_some_and(|s| s.state == SessionState::Working && r.interrupted != Some(true))
    };
    let mut out = Vec::new();
    for h in rows.iter().filter(|r| r.closed_at.is_none() && head[&r.uid] == r.uid) {
        let work: Vec<&Row> = rows.iter().filter(|r| head[&r.uid] == h.uid).collect();
        let members: Vec<&Row> = work.iter().copied().filter(|r| !r.is_plan()).collect();
        let changed = work.iter().map(|r| r.updated_at.as_str()).max().unwrap_or_default();
        if changed > cutoff || members.is_empty() || members.iter().any(|r| !with_tasks.contains(r.uid.as_str()) && working(r)) {
            continue;
        }
        let mut add = |row: &Row, why: String| {
            let session = all.and_then(|all| row.pane_id.as_deref().and_then(|p| session_of(all, p))).map(|s| resolve::display_name(s).into_owned());
            out.push(Stale { work: h.uid.clone(), row: row.clone(), session: session.filter(|_| !row.is_plan() && !row.elsewhere), changed: changed.to_string(), why })
        };
        let open: Vec<&Row> = members.iter().copied().filter(|r| holds_open(r, &with_tasks)).collect();
        if held.contains(&h.uid) {
            add(h, "reopened: it stays open until a task in it changes state".into());
        } else if open.is_empty() {
            add(h, "every task is closed: it closes at the next ledger write".into());
        }
        for r in open {
            add(r, stale_why(r, with_tasks.contains(r.uid.as_str()), all));
        }
    }
    out
}

/// The rows of `ledger stale` as a table.
pub(super) fn print_stale(list: &[Stale]) {
    let table: Vec<Vec<String>> = list
        .iter()
        .map(|s| {
            vec![
                s.work.clone(),
                s.row.uid.clone(),
                s.row.kind.clone(),
                s.row.shown_state().to_string(),
                s.row.outcome.clone().unwrap_or_default(),
                s.row.owner.clone(),
                s.row.project.clone(),
                s.changed.clone(),
                s.why.clone(),
            ]
        })
        .collect();
    print::table(&["WORK", "UID", "KIND", "STATE", "OUTCOME", "OWNER", "PROJECT", "CHANGED", "WHY"], &table);
}

/// The order of the groups in `ls`.
pub(super) fn rank(bucket: Option<&str>) -> u8 {
    match bucket {
        Some(WORKING) => 0,
        Some(OPEN) => 1,
        _ => 2,
    }
}

/// Each plan with its tasks under it, and each hand-off with its tasks under
/// it, by id. A row whose parent is not in `rows` stands alone. The number
/// is the depth: 0 at the top.
pub(super) fn tree(rows: Vec<Row>) -> Vec<(Row, usize)> {
    let uids: std::collections::HashSet<String> = rows.iter().map(|r| r.uid.clone()).collect();
    let under = |r: &Row| r.parent.as_ref().is_some_and(|p| uids.contains(p));
    let (children, top): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(under);
    fn add(out: &mut Vec<(Row, usize)>, r: Row, depth: usize, children: &[Row]) {
        let uid = r.uid.clone();
        out.push((r, depth));
        for c in children.iter().filter(|c| c.parent.as_deref() == Some(&uid)) {
            if depth < 3 {
                add(out, c.clone(), depth + 1, children);
            }
        }
    }
    let mut out = Vec::new();
    for r in top {
        add(&mut out, r, 0, &children);
    }
    out
}

/// A result path as the table shows it: from the agent's folder when it is in
/// there, else with `~`.
fn shown_path(p: &str) -> String {
    let p = Path::new(p);
    let base = path().ok().and_then(|l| l.parent().map(Path::to_path_buf));
    match base.as_deref().and_then(|b| p.strip_prefix(b).ok()) {
        Some(rel) => rel.display().to_string(),
        None => print::tilde(p),
    }
}

/// Rows grouped by bucket. WORK names each group on its first row. `closed`:
/// add the CLOSED column, the work head's stamp.
pub(super) fn print_rows(rows: &[(Row, usize)], closed: bool) {
    let yn = |l: Option<bool>| match l {
        Some(true) => "yes",
        Some(false) => "no",
        None => "?",
    };
    let refs = rows.iter().any(|(r, _)| r.reference.is_some());
    let types = rows.iter().any(|(r, _)| r.task_type.is_some());
    let sockets = rows.iter().any(|(r, _)| r.elsewhere);
    let owners = rows.iter().any(|(r, _)| r.owner != GRAND);
    let outcomes = rows.iter().any(|(r, _)| r.outcome.is_some());
    let table: Vec<Vec<String>> = rows
        .iter()
        .enumerate()
        .map(|(i, (r, child))| {
            let first = i == 0 || rows[i - 1].0.bucket != r.bucket;
            let mut row = vec![
                if first { r.bucket.unwrap_or_default().to_string() } else { String::new() },
                if *child > 0 { format!("{}└ {}", "  ".repeat(child - 1), r.id) } else { r.id.to_string() },
                r.uid.clone(),
                r.shown_state().to_string(),
            ];
            if outcomes {
                row.push(r.outcome.clone().unwrap_or_default());
            }
            row.extend([
                if r.is_plan() {
                    "plan".into()
                } else if r.is_handoff() {
                    format!("handoff {}", print::short_id(r.pane_id.as_deref().unwrap_or("")))
                } else {
                    print::short_id(r.pane_id.as_deref().unwrap_or("")).to_string()
                },
                if r.is_plan() { "-".into() } else if r.elsewhere { "elsewhere".into() } else { yn(r.live).to_string() },
                r.project.clone(),
                clock().stamp_utc(&r.sent_at),
                r.result_path.as_deref().map(shown_path).unwrap_or_default(),
            ]);
            if refs {
                row.push(r.reference.clone().unwrap_or_default());
            }
            if types {
                row.push(r.task_type.clone().unwrap_or_default());
            }
            if sockets {
                row.push(if r.elsewhere { r.socket.clone().unwrap_or_default() } else { String::new() });
            }
            if owners {
                row.push(r.owner.clone());
            }
            if closed {
                row.push(r.closed_at.as_deref().map(|c| clock().stamp_utc(c)).unwrap_or_default());
            }
            row.push(one_line(&r.task));
            row
        })
        .collect();
    let mut header = vec!["WORK", "ID", "UID", "STATE"];
    if outcomes {
        header.push("OUTCOME");
    }
    header.extend(["PANE", "LIVE", "PROJECT", "SENT", "RESULT"]);
    if refs {
        header.push("REF");
    }
    if types {
        header.push("TYPE");
    }
    if sockets {
        header.push("SOCKET");
    }
    if owners {
        header.push("OWNER");
    }
    if closed {
        header.push("CLOSED");
    }
    header.push("TASK");
    print::table(&header, &table);
}

/// The text on one line, for a table cell: line breaks and runs of space
/// become one space.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One row, a field per line, as `show` prints it. `closed`: the work
/// head's stamp.
pub(super) fn print_one(r: &Row, closed: Option<&str>) {
    let yn = |l: Option<bool>| l.map_or("?", |l| if l { "yes" } else { "no" });
    let mut f: Vec<(&str, String)> = vec![("id", r.id.to_string()), ("uid", r.uid.clone()), ("kind", r.kind.clone()), ("state", r.shown_state().to_string())];
    if let Some(o) = &r.outcome {
        f.push(("outcome", o.clone()));
    }
    if let Some(p) = &r.parent {
        f.push(("plan", p.clone()));
    }
    if !r.is_plan() {
        f.push(("pane", r.pane_id.clone().unwrap_or_default()));
        f.push(("live", if r.elsewhere { "elsewhere".into() } else { yn(r.live).into() }));
        if let Some(s) = &r.socket {
            f.push(("socket", s.clone()));
        }
    }
    f.extend([
        ("owner", r.owner.clone()),
        ("project", r.project.clone()),
        ("sent", clock().stamp_utc(&r.sent_at)),
        ("updated", clock().stamp_utc(&r.updated_at)),
        ("reported", r.reported_at.as_deref().map_or_else(|| "no".into(), |x| clock().stamp_utc(x))),
        ("work", r.bucket.unwrap_or_default().to_string()),
        ("closed", closed.map_or_else(|| "no".into(), |x| clock().stamp_utc(x))),
    ]);
    if let Some(d) = &r.work_dir {
        f.push(("folder", d.clone()));
    }
    if let Some(p) = &r.result_path {
        f.push(("result", p.clone()));
    }
    if let Some(x) = &r.expects {
        f.push(("expects", x.clone()));
    }
    if let Some(x) = &r.commit_ref {
        f.push(("commit", x.clone()));
    }
    if let Some(x) = &r.flushed_at {
        f.push(("flushed", clock().stamp_utc(x)));
    }
    if let Some(x) = &r.title {
        f.push(("title", x.clone()));
    }
    if let Some(x) = &r.reference {
        f.push(("ref", x.clone()));
    }
    if let Some(x) = &r.task_type {
        f.push(("type", x.clone()));
    }
    f.push(("task", r.task.clone()));
    print::table(&["", ""], &f.into_iter().map(|(k, v)| vec![k.to_string(), v]).collect::<Vec<_>>());
}

/// The delivery attempts under `show`: one line each, oldest first, then
/// the last failure. None prints nothing.
pub(super) fn print_attempts(attempts: &[super::delivery::Attempt]) {
    if attempts.is_empty() {
        return;
    }
    println!();
    let table: Vec<Vec<String>> = attempts
        .iter()
        .map(|a| {
            vec![
                a.id.to_string(),
                a.kind.clone(),
                print::short_id(&a.session).to_string(),
                a.session_gen.map(|g| g.to_string()).unwrap_or_default(),
                a.bytes.to_string(),
                a.sha256.chars().take(12).collect(),
                clock().stamp_utc(&a.started_at),
                a.shown_evidence().to_string(),
                a.code.map(|c| c.to_string()).unwrap_or_default(),
            ]
        })
        .collect();
    print::table(&["DELIVERY", "KIND", "SESSION", "GEN", "BYTES", "SHA256", "STARTED", "EVIDENCE", "CODE"], &table);
    if let Some(a) = attempts.iter().rev().find(|a| a.failure.is_some()) {
        println!("last failure: delivery {}: {}", a.id, a.failure.as_deref().unwrap_or_default());
    }
}

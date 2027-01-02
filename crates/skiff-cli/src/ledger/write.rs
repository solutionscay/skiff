//! The write side: inserts, the owner and the caller's authority, sends, state changes, closing, reopening and pruning.
use super::paths::{label, make_work_folder, new_uid, result_in, results_dir, work_folder};
use super::read::{head, join, join_handoff, live, one, project_of, state, top, under};
use super::delivery;
use super::schema::{open_at, NOW};
use crate::{resolve, sessions};
use anyhow::Context;
use anyhow::{bail, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use skiff_client::ledger::{gen, main_name, path, rows, skipper_name, stored, Row, GRAND, INTERRUPTED_OUTCOME, UNOBSERVED};
use skiff_core::{
    session::{Role, SessionInfo},
    state,
};
use std::path::Path;

/// A row for [`insert`].
pub(super) struct New {
    pub(super) plan: bool,
    /// The plan's id or uid.
    pub(super) parent: Option<String>,
    pub(super) pane_id: Option<String>,
    pub(super) pane_gen: Option<i64>,
    pub(super) project: String,
    pub(super) task: String,
    pub(super) title: Option<String>,
    pub(super) state: String,
    pub(super) result: Option<String>,
    pub(super) reference: Option<String>,
    pub(super) task_type: Option<String>,
    /// The socket of the pane.
    pub(super) socket: Option<String>,
    /// [`GRAND`], or a project Skipper's project.
    pub(super) owner: String,
    /// A hand-off: a task for a project Skipper.
    pub(super) handoff: bool,
    /// The evidence the task should leave: `result` or `commit`.
    pub(super) expects: Option<String>,
}

/// Adds a row with a new uid, and makes its work folder (see
/// [`work_folder`]). The result path is `result.md` in it (`plan.md` for a
/// plan) unless the row names one. A parent is joined as [`join`] does.
/// Returns the id, the uid, the result path and the plan's uid.
pub(super) fn insert(db: &mut Connection, file: &Path, n: New) -> Result<(i64, String, String, Option<String>)> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let out = insert_in(&tx, file, n)?;
    tx.commit()?;
    Ok(out)
}

/// [`insert`] inside the caller's transaction `tx`, which commits it.
pub(super) fn insert_in(tx: &Connection, file: &Path, n: New) -> Result<(i64, String, String, Option<String>)> {
    // A schedule's run takes its agent step as it is: no plan wraps the run.
    let parent = n
        .parent
        .as_deref()
        .map(|p| match one(tx, p) {
            Ok(run) if run.schedule.is_some() => Ok(run),
            _ if n.handoff => join_handoff(tx, file, p),
            _ => join(tx, file, p),
        })
        .transpose()?;
    let uid = new_uid(tx)?;
    // A hand-off's folder goes with the project Skipper's, not in the plan's folder.
    let (results, above) = if n.handoff { (results_dir(file, &n.project), None) } else { (results_dir(file, &n.owner), parent.as_ref()) };
    let dir = work_folder(&results, &uid, label(n.title.as_deref(), &n.task), above);
    make_work_folder(&dir)?;
    let result = n.result.map(|r| absolute(&r)).unwrap_or_else(|| result_in(&dir, n.plan).display().to_string());
    let kind = match (n.plan, n.handoff) {
        (true, _) => "plan",
        (_, true) => "handoff",
        _ => "task",
    };
    tx.execute(
        &format!(
            "INSERT INTO tasks (uid, kind, parent, pane_id, pane_gen, project, task, sent_at, state, result_path, ref, updated_at, type, socket, title, owner, work_dir, expects)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, {NOW}, ?8, ?9, ?10, {NOW}, ?11, ?12, ?13, ?14, ?15, ?16)"
        ),
        params![
            uid,
            kind,
            parent.as_ref().map(|p| &p.uid),
            n.pane_id,
            n.pane_gen,
            n.project,
            n.task,
            n.state,
            stored(file.parent(), &result),
            n.reference,
            n.task_type,
            n.socket,
            n.title,
            n.owner,
            stored(file.parent(), &dir.display().to_string()),
            n.expects
        ],
    )?;
    let id = tx.last_insert_rowid();
    Ok((id, uid, result, parent.map(|p| p.uid)))
}

/// A result path the caller named, as a full path: a relative one is from
/// the caller's folder. The ledger then stores it relative to the agent's
/// folder when it lies inside it (see [`stored`]).
pub(super) fn absolute(path: &str) -> String {
    std::path::absolute(path).map(|p| p.display().to_string()).unwrap_or_else(|_| path.to_string())
}

/// The session that owns the ledger, and its socket.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Owner {
    pub(super) session: String,
    pub(super) socket: String,
}

pub(super) fn owner(db: &Connection) -> Result<Option<Owner>> {
    let mut st = db.prepare("SELECT session, socket FROM owner WHERE id = 1")?;
    let mut it = st.query_map([], |r| Ok(Owner { session: r.get(0)?, socket: r.get(1)? }))?;
    Ok(it.next().transpose()?)
}

fn set_owner(db: &Connection, session: &str, socket: &Path) -> Result<()> {
    db.execute(
        &format!("INSERT INTO owner (id, session, socket, since) VALUES (1, ?1, ?2, {NOW}) ON CONFLICT (id) DO UPDATE SET session = ?1, socket = ?2, since = {NOW}"),
        params![session, socket.display().to_string()],
    )?;
    Ok(())
}

/// The owner is `session` on `socket`.
fn is_owner(cur: Option<&Owner>, session: &str, socket: &Path) -> bool {
    cur.is_some_and(|o| o.session == session && state::same_socket(Path::new(&o.socket), socket))
}

/// The Skiff agent session of `socket` may take the ledger from `cur`: when
/// it has no owner, when the owner was on the same daemon (a new Skiff agent
/// session there replaces the old one), or when `socket` is the live one. A
/// daemon runs one Skiff agent, so the live agent always wins, and an agent
/// on another socket never takes the live agent's ledger.
fn may_claim(cur: Option<&Owner>, socket: &Path) -> bool {
    match cur {
        None => true,
        Some(o) => state::same_socket(Path::new(&o.socket), socket) || state::is_live(socket),
    }
}

/// Records `session`, the Skiff agent's session on `socket`, as the owner,
/// when [`may_claim`] allows it. `skiff skipper` and the agent's `skiff
/// watch` call it, so a new Skiff agent session takes over at its start.
pub fn claim(socket: &Path, session: &str) -> Result<()> {
    claim_at(&path()?, socket, session)
}

pub(super) fn claim_at(file: &Path, socket: &Path, session: &str) -> Result<()> {
    if !file.parent().is_some_and(Path::is_dir) {
        return Ok(());
    }
    let db = open_at(file)?;
    let tx = db.unchecked_transaction()?;
    let cur = owner(&tx)?;
    if is_owner(cur.as_ref(), session, socket) {
        return Ok(());
    }
    if !may_claim(cur.as_ref(), socket) {
        let o = cur.expect("only an owner refuses");
        let name = main_name();
        bail!("this ledger is {name}'s on {}. Do ledger work from {name} there", o.socket);
    }
    set_owner(&tx, session, socket)?;
    tx.commit()?;
    Ok(())
}

/// Who changes the ledger: a coordinator, or the person.
#[derive(Debug, Clone, PartialEq)]
pub enum Caller {
    /// The grand Skipper: the Skiff agent session that owns the ledger.
    Grand,
    /// A project or fleet Skipper, with its scope: a project's name, or
    /// `fleet:<fleet>`.
    Project(String),
    /// A shell pane, or a shell outside Skiff with `--person`.
    Person,
}

impl Caller {
    /// The owner of the rows this caller adds. The person's rows are the
    /// grand Skipper's.
    pub(super) fn owner(&self) -> &str {
        match self {
            Caller::Project(p) => p,
            Caller::Grand | Caller::Person => GRAND,
        }
    }

    /// The caller may change `r`: the person any row, a coordinator its own.
    fn owns(&self, r: &Row) -> bool {
        *self == Caller::Person || r.owner == self.owner()
    }

    /// Refuses a row the caller does not own.
    pub(super) fn check(&self, r: &Row) -> Result<()> {
        if self.owns(r) {
            return Ok(());
        }
        let ask = if r.owner == GRAND { format!("Ask {}", main_name()) } else { format!("Ask that {}", skipper_name()) };
        bail!("{} is {}'s {}. {ask} to change it", r.uid, who(&r.owner), kind_word(&r.kind))
    }

    /// A project Skipper may also report the hand-off it was given: set its
    /// state and its result, and nothing else.
    pub(super) fn check_report(&self, r: &Row) -> Result<()> {
        match self {
            Caller::Project(p) if r.is_handoff() && r.project == *p => Ok(()),
            _ => self.check(r),
        }
    }

    /// Refuses a parent the caller may not add under. A coordinator adds
    /// under its own plans. Under a hand-off, only its project's Skipper
    /// (or the person) adds; the grand Skipper cannot. Returns the owner of
    /// the new row.
    pub(super) fn check_parent(&self, p: &Row) -> Result<String> {
        if p.is_handoff() {
            return match self {
                Caller::Project(me) if *me == p.project => Ok(me.clone()),
                Caller::Person => Ok(p.project.clone()),
                _ => bail!("{} is a hand-off to {}. Ask that Skipper to add tasks under it", p.uid, who(&p.project)),
            };
        }
        self.check(p)?;
        Ok(if *self == Caller::Person { p.owner.clone() } else { self.owner().to_string() })
    }
}

/// What a change to the ledger from `me` (`$SKIFF_SESSION`), whose session
/// on `socket` is `s`, may do.
#[derive(Debug, PartialEq)]
pub(super) enum Writer {
    Yes(Caller),
    /// The Skiff agent of this socket takes the ledger first.
    Claim,
    /// A Skipper a fleet Skipper took over: it ends when idle.
    Retired,
    No,
}

/// A shell pane is a person: it may. A shell outside Skiff (no `me`) may only
/// with `person` (`--person`): an agent there has no `SKIFF_SESSION` either,
/// and nothing else tells the two apart. The owner may, as the grand
/// Skipper. A project Skipper may, for its project. Any other pane is
/// refused, a Skiff agent on another socket included, unless [`may_claim`]
/// lets the Skiff agent of `socket` take it.
pub(super) fn writer(me: Option<&str>, s: Option<&SessionInfo>, cur: Option<&Owner>, socket: &Path, person: bool) -> Writer {
    let Some(me) = me else { return if person { Writer::Yes(Caller::Person) } else { Writer::No } };
    if is_owner(cur, me, socket) {
        return Writer::Yes(Caller::Grand);
    }
    match s {
        Some(s) if s.coordinator && may_claim(cur, socket) => Writer::Claim,
        Some(s) if s.retiring => Writer::Retired,
        Some(s) if s.skipper.is_some() && !s.coordinator => Writer::Yes(Caller::Project(s.skipper.clone().unwrap_or_default())),
        Some(s) if s.role == Role::Shell && !s.coordinator => Writer::Yes(Caller::Person),
        _ => Writer::No,
    }
}

/// Who calls, from `$SKIFF_SESSION` and the live sessions. Refuses a pane
/// that may not change the ledger. It runs before the change.
pub(super) async fn check_writer(socket: &Path, db: &Connection, person: bool) -> Result<Caller> {
    let me = std::env::var("SKIFF_SESSION").ok().filter(|s| !s.is_empty());
    let cur = owner(db)?;
    let all = match &me {
        Some(m) if !is_owner(cur.as_ref(), m, socket) => live(socket).await.unwrap_or_default(),
        _ => Vec::new(),
    };
    let s = me.as_deref().and_then(|m| all.iter().find(|s| s.id == m));
    match writer(me.as_deref(), s, cur.as_ref(), socket, person) {
        Writer::Yes(c) => {
            // A takeover that comes between this check and the write fences it.
            if let (Caller::Project(_), Some(s)) = (&c, s) {
                skiff_client::ledger::guard_writer(db, &s.id)?;
            }
            Ok(c)
        }
        Writer::Claim => set_owner(db, &s.expect("a claim has a session").id, socket).map(|_| Caller::Grand),
        Writer::Retired => {
            let s = s.expect("a retired caller has a session");
            let project = project_of(s);
            let fleet = skiff_core::config::load().ok().and_then(|c| c.projects.into_iter().find(|p| p.name == project)).and_then(|p| p.fleet);
            // A fleet Skipper that runs took it over, else Admiral did.
            match fleet.filter(|f| skiff_client::skipper::find_fleet(&all, f).is_some()) {
                Some(f) => bail!("the {f} Skipper commands {project} now. This session ends when it is idle"),
                None => bail!("{} took this Skipper over. This session ends when it is idle", main_name()),
            }
        }
        Writer::No if me.is_none() => bail!("this shell is outside Skiff, so Skiff cannot tell a person from an agent. If you are the person, run the command again with --person"),
        Writer::No => bail!("{}", refusal(cur.as_ref(), s.is_some_and(|s| s.coordinator))),
    }
}

/// The refusal for an agent pane. `skipper`: the caller is Skipper on
/// another socket, which may not take the ledger.
pub(super) fn refusal(cur: Option<&Owner>, skipper: bool) -> String {
    match cur {
        Some(o) if skipper => format!("this ledger is {}'s on {}. Ask {} there to make this change", main_name(), o.socket, main_name()),
        Some(_) => format!("only {} and the project and fleet {}s change the ledger. Ask {} to make this change", main_name(), skipper_name(), main_name()),
        None => format!("this ledger has no {} yet. Start {} in the Skiff app, then ask it to make this change", main_name(), main_name()),
    }
}

/// "Admiral", "the <project> project Skipper" or "the <fleet> fleet
/// Skipper": a row's owner, or a hand-off's scope.
pub(super) fn who(owner: &str) -> String {
    match (owner, skiff_client::skipper::scope_fleet(owner)) {
        (GRAND, _) => main_name(),
        (_, Some(f)) => format!("the {f} fleet {}", skipper_name()),
        (p, _) => format!("the {p} project {}", skipper_name()),
    }
}

/// A fleet Skipper sends only into the projects of its fleet, as
/// `projects.toml` has it now. Refuses a pane in another project, with
/// both names. Any other caller may send anywhere.
pub(super) fn check_scope(caller: &Caller, s: &SessionInfo) -> Result<()> {
    let Caller::Project(scope) = caller else { return Ok(()) };
    let Some(fleet) = skiff_client::skipper::scope_fleet(scope) else { return Ok(()) };
    let cfg = skiff_core::config::load()?;
    let project = project_of(s);
    if cfg.projects.iter().any(|p| p.name == project && p.fleet.as_deref() == Some(fleet)) {
        return Ok(());
    }
    bail!("pane {} is in {project}, which is not in {fleet}. Nothing changed", resolve::display_name(s))
}

/// What `handoff SCOPE` names: a project or a fleet, as an owner key.
#[derive(Debug, PartialEq)]
pub(crate) enum Scope {
    Project(String),
    Fleet(String),
}

/// Reads SCOPE: `project:NAME`, `fleet:NAME`, or a bare name that is one
/// of the two. A bare name that is both is refused with both spellings.
pub(crate) fn scope(cfg: &skiff_core::config::Config, arg: &str) -> Result<Scope> {
    if let Some(p) = arg.strip_prefix("project:") {
        return Ok(Scope::Project(p.to_string()));
    }
    if let Some(f) = skiff_client::skipper::scope_fleet(arg) {
        if !skiff_client::skipper::is_fleet(cfg, f) {
            bail!("no fleet {f:?} in {}", skiff_core::config::config_path().display());
        }
        return Ok(Scope::Fleet(f.to_string()));
    }
    let project = cfg.projects.iter().any(|p| p.name == arg);
    match (project, skiff_client::skipper::is_fleet(cfg, arg)) {
        (true, true) => bail!("{arg} is a project and a fleet. Use project:{arg} or fleet:{arg}. Nothing changed"),
        (false, true) => Ok(Scope::Fleet(arg.to_string())),
        _ => Ok(Scope::Project(arg.to_string())),
    }
}

/// "hand-off" for `handoff`, else the kind as it is.
pub(super) fn kind_word(kind: &str) -> &str {
    match kind {
        "handoff" => "hand-off",
        k => k,
    }
}

/// What `ledger send` and `ledger add --send` type, and how.
pub struct SendOpts {
    /// Default: the task text and its result path.
    pub text: Vec<String>,
    pub enter: bool,
    pub shell: bool,
    /// The exact session the caller saw, by id and generation: the send
    /// goes to it, read on the connection that sends, or nowhere.
    pub expect: Option<(String, i64)>,
}

/// A failed check, including conflicts discovered after input reached the pane.
#[derive(Debug)]
pub(crate) struct Refusal {
    pub reason: &'static str,
    pub line: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.line)
    }
}

impl std::error::Error for Refusal {}

pub(super) fn refused(reason: &'static str, line: String) -> anyhow::Error {
    anyhow::Error::new(Refusal { reason, line })
}

/// The live session `id`, exactly, with the generation `gen`: a restore
/// reuses the id with a new start. Anything else refuses before an action.
/// No name or prefix lookup.
pub(super) fn live_session<'a>(all: &'a [SessionInfo], id: &str, generation: Option<i64>) -> Result<&'a SessionInfo> {
    let live = all.iter().find(|s| s.id == id && s.state != skiff_core::session::SessionState::Done);
    match live {
        Some(s) if generation.is_some() && gen(s) == generation => Ok(s),
        Some(s) => Err(refused("changed", format!(
            "session {id} restarted since the task was shown (generation {}, not {}). Nothing was stopped or sent",
            gen(s).map_or_else(|| "?".to_owned(), |g| g.to_string()),
            generation.map_or_else(|| "?".to_owned(), |g| g.to_string())
        ))),
        None => Err(refused("changed", format!("session {id} is gone. Nothing was stopped or sent"))),
    }
}

/// Why `row`, whose pane is `s` now, cannot be sent: only a pending task,
/// one a restart interrupted, or a blocked one whose last attempt was not
/// delivered (`last_undelivered`: refused, or not confirmed) has a send to
/// make. The person handles the pane first.
pub(super) fn unsendable(row: &Row, s: Option<&SessionInfo>, last_undelivered: bool) -> Option<String> {
    if row.is_plan() {
        return Some(format!("ledger row {} is a plan: it has no pane to send to", row.uid));
    }
    let retry = row.state == "blocked" && last_undelivered;
    if row.state != "pending" && !retry && !row.interrupted_in(s) {
        return Some(format!("task {} is {}, not pending or interrupted. Nothing was sent", row.uid, row.state));
    }
    s.is_none().then(|| format!("the pane of task {} is gone. Nothing was sent", row.uid))
}

/// The open tasks of `owner` that hold the pane `pane` on `socket`: sent or
/// blocked, other than the row `except`. A hand-off holds nothing, and
/// neither does a schedule step: a Skipper's pane takes many hand-offs, and
/// a schedule sends each run to the same pane.
pub(super) fn holders(db: &Connection, pane: &str, socket: &Path, owner: &str, except: Option<i64>) -> Result<Vec<Row>> {
    let all = rows(
        db,
        "WHERE kind = 'task' AND state IN ('sent', 'blocked') AND pane_id = ?1
         AND (parent IS NULL OR parent NOT IN (SELECT uid FROM tasks WHERE schedule IS NOT NULL))",
        Some(&pane),
    )?;
    Ok(all.into_iter().filter(|r| r.owner == owner && Some(r.id) != except && r.socket_other_than(socket).is_none()).collect())
}

/// Lock slots for [`pane_lock`]: a few files, whatever the number of panes.
const PANE_LOCKS: u32 = 32;

fn pane_lock_file(file: &Path, pane: &str) -> Result<std::fs::File> {
    // FNV-1a: the same slot in every build.
    let hash = pane.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let dir = file.parent().context("the ledger has no folder")?.join(".locks");
    let lock = dir.join(format!("pane-{}.lock", hash % PANE_LOCKS));
    skiff_core::private_file::open_lock(&lock).with_context(|| format!("open {}", lock.display()))
}

/// Probe without waiting or taking the exclusive lock away from a sender.
pub(crate) fn sending(file: &Path, pane: &str) -> Result<bool> {
    use std::os::fd::AsRawFd;
    let f = pane_lock_file(file, pane)?;
    // SAFETY: the descriptor is open for the call. Drop releases the shared lock.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == 0 {
        return Ok(false);
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::WouldBlock { Ok(true) } else { Err(e.into()) }
}

/// Holds the pane `pane` for one send, across processes, until the file it
/// returns is dropped. Take it before [`holders`] and keep it through the
/// send: a second send to the pane then waits, and sees the first one's task.
/// Panes share [`PANE_LOCKS`] files beside the ledger `file`; two panes in
/// one slot only wait for each other.
pub(super) fn pane_lock(file: &Path, pane: &str) -> Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    let f = pane_lock_file(file, pane)?;
    // SAFETY: the descriptor is open for the call.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(std::io::Error::last_os_error()).with_context(|| format!("lock pane {pane}"));
    }
    Ok(f)
}

/// Refuses a send to a pane that `held` names: one pane works on one task.
pub(super) fn check_free(held: &[Row], replace: bool) -> Result<()> {
    if replace || held.is_empty() {
        return Ok(());
    }
    let named: Vec<String> = held
        .iter()
        .map(|r| format!("task {}{} ({})", r.uid, r.title.as_deref().map(|t| format!(" \"{t}\"")).unwrap_or_default(), r.state))
        .collect();
    let first = &held[0].uid;
    Err(refused("held", format!(
        "the pane holds {}. Set it done first (skiff ledger update {first} --outcome O), or pass --replace to close it as interrupted. Nothing was sent",
        named.join(", ")
    )))
}

/// Closes the tasks `held` as replaced or interrupted (`verb`), in one
/// transaction: done, outcome interrupted, and reported, since the
/// coordinator chose it. A row that left sent or blocked since the read
/// keeps its own state.
pub(super) fn replace(db: &mut Connection, held: &[Row], verb: &str) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for r in held {
        let n = tx.execute(
            &format!("UPDATE tasks SET state = 'done', outcome = ?2, reported_at = {NOW}, updated_at = {NOW} WHERE id = ?1 AND state IN ('sent', 'blocked')"),
            params![r.id, INTERRUPTED_OUTCOME],
        )?;
        if n == 1 {
            super::say(&format!("{verb} task {}: done, interrupted", r.uid));
        }
    }
    tx.commit()?;
    Ok(())
}

/// The text a task goes out with when no text is given. A hand-off says how
/// to report it.
pub(super) fn message(row: &Row) -> String {
    let task = row.task.trim();
    if row.is_handoff() {
        let path = row.result_path.as_deref().unwrap_or("your results folder");
        let folder = row.work_dir.as_deref().map(|d| format!(" Put everything for this hand-off in {d}. Your tasks for it get their folders in it.")).unwrap_or_default();
        return format!(
            "Hand-off {uid}: {task}{folder} Add your tasks for it with --parent {uid}. When they are done, write the result to {path}, then run: skiff ledger update {uid} --state done --result {path}{brief}",
            uid = row.uid,
            brief = super::brief::pointer(row).unwrap_or_default()
        );
    }
    match (row.work_dir.as_deref(), row.result_path.as_deref()) {
        (Some(d), Some(p)) => format!("{task} Put everything for this task in {d}: the result, screenshots, scratch copies and worktrees. Write your result to {p}."),
        (None, Some(p)) => format!("{task} Write your result to {p}."),
        _ => task.to_string(),
    }
}

/// The state a task takes after `send` exits with `code`. A refusal typed
/// nothing, so the task keeps its state. A send not confirmed (exit 11: the
/// paste did not show; exit 8: Enter started no turn) set the pane to need
/// the person.
pub(super) fn state_after(code: i32) -> Option<&'static str> {
    match code {
        0 => Some("sent"),
        sessions::NO_TURN | sessions::PASTE_UNSEEN => Some("blocked"),
        _ => None,
    }
}

// Compare nullable fields with IS. Use the same snapshot for delivery and repair.
const SAME_SEND: &str = "id = ?1 AND uid = ?2 AND state = ?3 AND pane_id IS ?4 AND pane_gen IS ?5 AND task = ?6";

fn changed(row: &Row) -> anyhow::Error {
    refused("changed", format!("task {} changed. Check the task and its pane", row.uid))
}

pub(super) fn check_send(db: &Connection, row: &Row) -> Result<()> {
    let same: bool = db.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM tasks WHERE {SAME_SEND})"),
        params![row.id, row.uid, row.state, row.pane_id, row.pane_gen, row.task],
        |r| r.get(0),
    )?;
    if !same {
        return Err(changed(row));
    }
    Ok(())
}

fn record_state(db: &Connection, row: &Row, state: &str, generation: Option<i64>) -> Result<()> {
    let count = db.execute(
        &format!("UPDATE tasks SET state = ?7, pane_gen = ?8, updated_at = {NOW} WHERE {SAME_SEND}"),
        params![row.id, row.uid, row.state, row.pane_id, row.pane_gen, row.task, state, generation],
    )?;
    if count == 0 {
        return Err(changed(row));
    }
    Ok(())
}

/// What the last send attempt of a pending or blocked `row` says before
/// it is sent again. A confirmed delivery (the state write after it
/// failed): the row is set sent, and `true`, nothing to send. An attempt
/// that did not finish, or is uncertain: the text may be in the pane, so
/// it refuses. Else `false`.
pub(super) fn settle_last_send(db: &Connection, row: &Row) -> Result<bool> {
    if !matches!(row.state.as_str(), "pending" | "blocked") {
        return Ok(false);
    }
    let attempts = delivery::of(db, &row.uid)?;
    let Some(last) = attempts.iter().rev().find(|a| a.kind == "send") else { return Ok(false) };
    match last.evidence.as_deref() {
        Some(w) if delivery::delivered(w) => {
            if row.pane_id.as_deref() != Some(last.session.as_str()) || row.pane_gen.is_none()
                || row.pane_gen != last.session_gen || delivery::identity(&message(row)).1 != last.sha256
            {
                return Err(changed(row));
            }
            record_state(db, row, "sent", row.pane_gen)?;
            super::say(&format!("task {} was delivered already (delivery {}): it is sent now. Nothing was sent", row.uid, last.id));
            Ok(true)
        }
        None | Some(delivery::UNCERTAIN) => bail!(
            "the last send of task {} (delivery {}) did not finish: its text may be in the pane. Check the pane. If the task went in, set it sent with skiff ledger update {} --state sent. Nothing was sent",
            row.uid, last.id, row.uid
        ),
        Some(_) => Ok(false),
    }
}

/// Sends the task `row` to its pane with `send`'s checks, then
/// records the outcome. Returns `send`'s exit code.
pub(super) async fn send_row(socket: &Path, db: &Connection, row: &Row, o: SendOpts) -> Result<i32> {
    if let Some(other) = row.socket_other_than(socket) {
        bail!("task {} went to a pane on {other}, not on {}. Nothing was sent", row.uid, socket.display());
    }
    let c = crate::connect(socket).await?;
    let all = c.list_sessions().await?;
    let s = match &o.expect {
        // The session the caller saw, on this connection, which sends.
        Some((id, g)) => Some(live_session(&all, id, Some(*g))?),
        None => row.pane_id.as_deref().and_then(|p| resolve::session(&all, p).ok()),
    };
    let last_undelivered = delivery::of(db, &row.uid)?.last().is_some_and(|a| a.evidence.as_deref().is_some_and(delivery::undelivered));
    if let Some(why) = unsendable(row, s, last_undelivered) {
        bail!(why);
    }
    let s = s.expect("checked");
    // The payload as it goes in: read now, so the record names it.
    let text = match o.text.as_slice() {
        [] => message(row),
        [dash] if dash == "-" => read_stdin()?,
        t => t.join(" "),
    };
    // Save the turn before delivery. A quiet pane can still show the end
    // of its previous turn when the scheduler next reads the session list.
    if let Some(parent) = &row.parent {
        let scheduled = db.execute("UPDATE schedules SET turn_seq=?2 WHERE active_run=?1", params![parent, i64::try_from(s.turn.seq)?])?;
        if scheduled != 0 && row.state == "pending" && row.pane_gen.is_some() && row.pane_gen != gen(s) {
            bail!("the scheduled session restarted. Nothing was sent");
        }
    }
    // Only callers with an exact target bind delivery to the original row.
    let guarded = o.expect.is_some();
    let attempt = if guarded {
        let tx = db.unchecked_transaction()?;
        let attempt = delivery::start(&tx, &row.uid, "send", &s.id, gen(s), &text)?;
        check_send(&tx, row)?;
        tx.commit()?;
        attempt
    } else {
        delivery::start(db, &row.uid, "send", &s.id, gen(s), &text)?
    };
    // The text is read already: `-` here is the text itself, not stdin.
    let sent = sessions::send_to_outcome(&c, s, sessions::Send { text: std::slice::from_ref(&text), enter: o.enter, raw: false, shell: o.shell, stdin: false }).await;
    let sent = match sent {
        Ok(sent) => sent,
        Err(e) => {
            // It may have typed before it failed: neither sent nor not.
            delivery::end_uncertain(db, attempt, &format!("{e:#}"))?;
            return Err(e);
        }
    };
    let code = sent.code;
    let e = delivery::Evidence::of_outcome(&sent, o.enter && sessions::is_agent(s));
    // Preserve delivery evidence even if another writer changed the task in flight.
    let tx = db.unchecked_transaction()?;
    delivery::end(&tx, attempt, e)?;
    let result = match (guarded, state_after(code)) {
        (true, Some(st)) => record_state(&tx, row, st, gen(s)),
        (true, None) => check_send(&tx, row),
        (false, Some(st)) => {
            // Plain sends and scheduled steps only require the state they read.
            tx.execute(
                &format!("UPDATE tasks SET state = ?2, pane_gen = ?3, updated_at = {NOW} WHERE id = ?1 AND state = ?4"),
                params![row.id, st, gen(s), row.state],
            )?;
            Ok(())
        }
        (false, None) => Ok(()),
    };
    tx.commit()?;
    if let Err(err) = result {
        if super::refusal_reason(&err) == Some("changed") {
            if delivery::delivered(e.word()) {
                return Err(refused("changed_after_delivery", format!("Task {} was delivered. The ledger row changed during delivery.", row.uid)));
            }
            if state_after(code) == Some("blocked") {
                return Err(refused("changed_after_input", format!("Task {} changed during delivery. Check the pane for unconfirmed input.", row.uid)));
            }
        }
        return Err(err);
    }
    let (bytes, sha) = delivery::identity(&text);
    let held = match sent.exact {
        Some(true) => ", box: exact",
        Some(false) => ", box: not exact",
        None => "",
    };
    super::say(&format!("delivery {attempt}: {bytes} bytes, sha256 {}, {}{held}", &sha[..12], e.word()));
    match state_after(code) {
        Some(st) => {
            if let Some(step) = sent.unconfirmed {
                eprintln!("skiff: task {} is blocked: {}. Its pane needs the person. Send it again with skiff ledger send {} --enter", row.uid, step.cause(), row.uid);
                tell_blocked(db, row, s, step);
            } else if st != "sent" {
                eprintln!("skiff: task {} is {st}", row.uid);
            }
        }
        None => eprintln!("skiff: task {} stays {}", row.uid, row.state),
    }
    Ok(code)
}

/// Tells the Skipper that owns `row`, and Admiral, that its send to the
/// pane `s` was not delivered: a note each, typed as a `[watch]` line when
/// it can take it. A blocked task on an idle pane never stays silent.
fn tell_blocked(db: &Connection, row: &Row, s: &SessionInfo, step: sessions::Unconfirmed) {
    let line = format!(
        "Task {uid} is blocked: {cause}. Pane {name} ({id}) needs the person. Tell the person now: name the pane and the failed step. When they have handled the pane, send it again with skiff ledger send {uid} --enter.",
        uid = row.uid,
        cause = step.cause(),
        name = resolve::display_name(s),
        id = crate::print::short_id(&s.id),
    );
    let tell = || -> Result<()> {
        db.execute_batch(skiff_client::ledger::OUTBOX)?;
        skiff_client::ledger::add_note_for(db, &row.owner, &line)?;
        if row.owner != GRAND {
            skiff_client::ledger::add_note_for(db, GRAND, &line)?;
        }
        Ok(())
    };
    if let Err(e) = tell() {
        eprintln!("skiff: cannot leave the note for the Skipper: {e:#}");
    }
}

/// All of stdin, for `-` in place of a text. Empty is an error: it would
/// store or send nothing.
pub(super) fn read_stdin() -> Result<String> {
    use std::io::Read;
    let mut buf = String::new();
    std::io::stdin().read_to_string(&mut buf).context("read stdin")?;
    if buf.trim().is_empty() {
        bail!("stdin is empty: `-` reads the text from stdin. Nothing changed");
    }
    Ok(buf)
}

/// Stamps the done tasks under the done hand-off `h`, a plan's in it included,
/// whoever owns them: the Skipper that owns them cannot tell the person, and
/// the hand-off's report does. Adds each failed or unobserved one to `bad`:
/// this stamp is the only one it gets. Returns how many took a stamp.
fn report_under(tx: &Connection, h: &Row, bad: &mut Vec<(String, Row)>) -> Result<usize> {
    let tasks = rows(tx, "WHERE kind = 'task' AND state = 'done' AND reported_at IS NULL AND (parent = ?1 OR parent IN (SELECT uid FROM tasks WHERE kind = 'plan' AND parent = ?1))", Some(&h.uid))?;
    for t in &tasks {
        tx.execute(&format!("UPDATE tasks SET reported_at = {NOW} WHERE id = ?1"), [t.id])?;
    }
    let n = tasks.len();
    bad.extend(tasks.into_iter().filter(Row::ended_badly).map(|t| (h.uid.clone(), t)));
    Ok(n)
}

/// Stamps `reported_at` on the done rows `ids` name, in one transaction.
/// A plan with tasks stamps its done tasks and leaves the others; a plan with
/// none is stamped itself. A hand-off is stamped itself, with the done tasks
/// under it (see [`report_under`]). A row that is not done, or that `caller`
/// does not own, refuses the lot. A first stamp stays. `all`: every done task
/// the caller owns, and every done plan with no task. Names on stderr each
/// failed or unobserved task a hand-off's report stamped. Returns how many
/// rows took a new stamp.
pub(super) fn report(db: &mut Connection, caller: &Caller, ids: &[String], all: bool) -> Result<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let stamp = format!("UPDATE tasks SET reported_at = {NOW} WHERE state = 'done' AND reported_at IS NULL");
    let mut n = 0;
    let mut bad = Vec::new();
    if all {
        let handoffs = if *caller == Caller::Person {
            rows(&tx, "WHERE kind = 'handoff' AND state = 'done'", None)?
        } else {
            rows(&tx, "WHERE kind = 'handoff' AND state = 'done' AND owner = ?1", Some(&caller.owner()))?
        };
        for h in &handoffs {
            n += report_under(&tx, h, &mut bad)?;
        }
        let mine = if *caller == Caller::Person { "1" } else { "owner = ?1" };
        let sql = format!("{stamp} AND {mine} AND (kind IN ('task', 'handoff') OR NOT EXISTS (SELECT 1 FROM tasks t WHERE t.parent = tasks.uid))");
        n += if *caller == Caller::Person { tx.execute(&sql, [])? } else { tx.execute(&sql, [caller.owner()])? };
    }
    for id in ids {
        let r = one(&tx, id)?;
        caller.check(&r)?;
        let tasks = if r.is_plan() { rows(&tx, "WHERE parent = ?1", Some(&r.uid))? } else { Vec::new() };
        if !tasks.is_empty() {
            for h in tasks.iter().filter(|t| t.is_handoff() && t.state == "done") {
                n += report_under(&tx, h, &mut bad)?;
            }
            n += tx.execute(&format!("{stamp} AND parent = ?1"), [&r.uid])?;
            continue;
        }
        if r.state != "done" {
            bail!("{} {} is {}, not done. Nothing changed", r.kind, r.uid, r.state);
        }
        if r.is_handoff() {
            n += report_under(&tx, &r, &mut bad)?;
        }
        n += tx.execute(&format!("{stamp} AND id = ?1"), [r.id])?;
    }
    tx.commit()?;
    for (h, t) in bad {
        eprintln!("skiff: hand-off {h} reported: its task {} {}. Tell the person", t.uid, t.outcome.unwrap_or_default());
    }
    Ok(n)
}

/// A row set to a state other than done opens again. That is new work: its
/// report and flush stamps go, and its work opens again. An old flush must not
/// settle the row when it is done again. A hand-off that closed unobserved and
/// is set done now is a late report: its stamp goes, so the watcher tells the
/// grand Skipper to read it.
pub(super) fn restate(db: &Connection, r: &Row, st: Option<&str>) -> Result<()> {
    if st == Some("done") && r.is_handoff() && r.outcome.as_deref() == Some(UNOBSERVED) {
        db.execute("UPDATE tasks SET reported_at = NULL WHERE id = ?1", [r.id])?;
    }
    if st.is_some_and(|s| s != "done") {
        // Only a done task has an outcome.
        db.execute("UPDATE tasks SET reported_at = NULL, flushed_at = NULL, outcome = NULL WHERE id = ?1", [r.id])?;
        db.execute("UPDATE tasks SET closed_at = NULL WHERE id = ?1", [top(db, r)?.id])?;
    }
    Ok(())
}

/// Stamps `closed_at` on the work `ids` name, in one transaction, and
/// `reported_at` on its done tasks not yet reported. Work with a task that is
/// not done, a hand-off's tasks included, refuses the lot, as does work
/// `caller` does not own. A first stamp stays. Returns how many work items
/// took a new stamp.
pub(super) fn close(db: &mut Connection, caller: &Caller, ids: &[String]) -> Result<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut n = 0;
    for id in ids {
        let r = head(&tx, id)?;
        caller.check(&r)?;
        let mut tasks = under(&tx, &r)?;
        if !r.is_plan() {
            tasks.insert(0, r.clone());
        }
        if let Some(t) = tasks.iter().find(|t| t.state != "done") {
            bail!("{} {} is {}, not done. Set it done or remove it first. Nothing changed", t.kind, t.uid, t.state);
        }
        if r.closed_at.is_some() {
            continue;
        }
        for t in tasks.iter().filter(|t| t.reported_at.is_none()) {
            tx.execute(&format!("UPDATE tasks SET reported_at = {NOW} WHERE id = ?1 AND kind IN ('task', 'handoff')"), [t.id])?;
        }
        n += tx.execute(&format!("UPDATE tasks SET closed_at = {NOW}, reopened_at = NULL WHERE id = ?1"), [r.id])?;
    }
    tx.commit()?;
    Ok(n)
}

/// Clears `closed_at` on the work `ids` name and stamps `reopened_at`, in one
/// transaction: the work stays open, also when it is done and reported, until
/// a task in it changes state. Open work takes the stamp too, so it does not
/// close by itself. Returns how many work items took it.
pub(super) fn reopen(db: &mut Connection, caller: &Caller, ids: &[String]) -> Result<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut n = 0;
    for id in ids {
        let r = head(&tx, id)?;
        caller.check(&r)?;
        n += tx.execute(&format!("UPDATE tasks SET closed_at = NULL, reopened_at = {NOW} WHERE id = ?1"), [r.id])?;
    }
    tx.commit()?;
    Ok(n)
}

pub(super) fn work_word(n: usize) -> &'static str {
    if n == 1 {
        "work item"
    } else {
        "work items"
    }
}

pub(super) fn rows_word(n: usize) -> &'static str {
    if n == 1 {
        "row"
    } else {
        "rows"
    }
}

/// `7d`, `12h`, `30m` or `45s`, in seconds.
pub(super) fn age(s: &str) -> Result<i64> {
    let unit = match s.chars().last() {
        Some('d') => 86_400,
        Some('h') => 3_600,
        Some('m') => 60,
        Some('s') => 1,
        _ => bail!("cannot read the age {s:?}. Use a number and d, h, m or s, such as 7d"),
    };
    let n: i64 = s[..s.len() - 1].parse().with_context(|| format!("cannot read the age {s:?}. Use a number and d, h, m or s, such as 7d"))?;
    Ok(n * unit)
}

/// The rows `prune` takes: the work `caller` owns closed at least `secs`
/// ago, each with its tasks. Open work never goes. `yes`: delete them. The
/// rule is [`skiff_client::ledger::prune_closed`], which the app runs too.
pub(super) fn prune(db: &mut Connection, caller: &Caller, secs: i64, yes: bool) -> Result<Vec<Row>> {
    skiff_client::ledger::prune_closed(db, |r| caller.owns(r), secs, yes)
}

/// The files and bytes under `dir`, never through a link.
pub(super) fn folder_size(dir: &Path) -> (u64, u64) {
    let mut out = (0, 0);
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match std::fs::symlink_metadata(e.path()) {
                Ok(m) if m.is_dir() => todo.push(e.path()),
                Ok(m) => out = (out.0 + 1, out.1 + if m.file_type().is_symlink() { 0 } else { m.len() }),
                Err(_) => {}
            }
        }
    }
    out
}

/// The state `ledger add` stores. `--send` adds the task as pending and
/// sends it. Else a task waits for `ledger send`, and a plan is sent.
pub(super) fn add_state(st: Option<&str>, plan: bool, send: bool) -> Result<&str> {
    match st {
        _ if send => Ok("pending"),
        Some(s) => state(s),
        None if plan => Ok("sent"),
        None => Ok("pending"),
    }
}

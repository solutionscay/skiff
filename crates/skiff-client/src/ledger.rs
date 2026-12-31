//! The read side of Skipper's ledger, `ledger.db` in its folder. The `skiff
//! ledger` commands write it; the CLI and the app read it with this code.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde::Serialize;
use skiff_core::{
    files, git,
    session::{SessionInfo, SessionState},
    state,
};

/// Shown in place of `sent` or `blocked` when the pane restarted since the
/// send. Never stored: the pane generation tells it.
pub const INTERRUPTED: &str = "interrupted";
/// Shown in place of an open state when the pane no longer exists, and in
/// place of `done` on a task that skiff set done for that reason (it has
/// `gone_at`).
pub const GONE: &str = "gone";

/// The rows a prune takes: each row whose work head closed at least `secs`
/// ago, with the tasks under it, for the work `owns` accepts. Open work
/// never goes, and a row goes only with its head. `yes`: delete them in the
/// same transaction that read them, so the rows returned are the rows that
/// went. Only the rows: result files and work folders stay. `skiff ledger
/// prune` and Settings › Disk use › Prune run this one rule; the CLI limits
/// an agent to its own rows through `owns`.
pub fn prune_closed(db: &mut Connection, owns: impl Fn(&Row) -> bool, secs: i64, yes: bool) -> Result<Vec<Row>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let cutoff: String = tx.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?1)", [format!("-{secs} seconds")], |r| r.get(0))?;
    let all = rows(&tx, "", None)?;
    let head = heads(&all);
    let old: std::collections::HashSet<&str> = all
        .iter()
        .filter(|r| owns(r) && r.closed_at.as_deref().is_some_and(|t| t <= cutoff.as_str()))
        .map(|r| r.uid.as_str())
        .collect();
    let gone: Vec<Row> = all.iter().filter(|r| old.contains(head[&r.uid].as_str())).cloned().collect();
    if yes {
        for r in &gone {
            // The row only: a result file stays where it is.
            tx.execute("DELETE FROM tasks WHERE id = ?1", [r.id])?;
        }
        tx.commit()?;
    }
    Ok(gone)
}

/// The ledger's rows by their work: `(open, closed)`. A row is closed when
/// its work head has `closed_at`. Read-only.
pub fn work_counts(file: &Path) -> Result<(u64, u64)> {
    let db = open_read(file)?;
    let all = rows(&db, "", None)?;
    let head = heads(&all);
    let closed: std::collections::HashSet<&str> = all.iter().filter(|r| r.closed_at.is_some()).map(|r| r.uid.as_str()).collect();
    let shut = all.iter().filter(|r| closed.contains(head[&r.uid].as_str())).count() as u64;
    Ok((all.len() as u64 - shut, shut))
}

/// The schema version, in `user_version`. 4 added `tasks.socket` and
/// `owner`, 5 added `tasks.reported_at`, 6 added `tasks.title`, 7 added
/// `tasks.closed_at`, 8 added `tasks.gone_at`, 9 added `tasks.owner` and the
/// `handoff` kind, 10 added `tasks.reopened_at`, 11 added `tasks.work_dir`
/// and `tasks.flushed_at`, 12 added `tasks.outcome`, `tasks.expects` and
/// `tasks.commit_ref`, 13 added the `deliveries` table, 14 added the `schedules`
/// table and `tasks.schedule`, 15 moved each schedule's prompt to its file, 16 added the
/// `journal` table and its triggers ([`JOURNAL`]); an older file from version 3 on takes each in place,
/// with its rows. The readers take a version 10 file: the version 11 and 12
/// columns read as empty there.
/// Version 17 adds schedule execution rules and checkpoints.
pub const VERSION: i64 = 17;

pub const COLUMNS: &str = "id, uid, kind, parent, pane_id, pane_gen, project, task, sent_at, state, result_path, ref, updated_at, type, socket, reported_at, title, closed_at, gone_at, owner";

/// The version 11 columns, or empty values on an older file.
fn columns_11(db: &Connection) -> rusqlite::Result<&'static str> {
    let n: i64 = db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name IN ('work_dir', 'flushed_at')", [], |r| r.get(0))?;
    Ok(if n == 2 { "work_dir, flushed_at" } else { "NULL, NULL" })
}

/// The version 12 columns, or empty values on an older file.
fn columns_12(db: &Connection) -> rusqlite::Result<&'static str> {
    let n: i64 = db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name IN ('outcome', 'expects', 'commit_ref')", [], |r| r.get(0))?;
    Ok(if n == 3 { "outcome, expects, commit_ref" } else { "NULL, NULL, NULL" })
}

/// The version 14 column, or an empty value on an older file.
fn columns_14(db: &Connection) -> rusqlite::Result<&'static str> {
    let n: i64 = db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name = 'schedule'", [], |r| r.get(0))?;
    Ok(if n == 1 { "schedule" } else { "NULL" })
}

/// How a done task ended, beside its state. Only a done task has one; a
/// task that opens again loses it. `None` on a done task: it was set done
/// before outcomes, or added done.
pub const SUCCEEDED: &str = "succeeded";
pub const FAILED: &str = "failed";
/// The task stopped before it ended, such as when its pane restarted, and
/// its coordinator chose not to go on.
pub const INTERRUPTED_OUTCOME: &str = "interrupted";
/// Nobody saw how it ended: its pane was gone, or its expected evidence was
/// missing when it was set done.
pub const UNOBSERVED: &str = "unobserved";
pub const OUTCOMES: [&str; 4] = [SUCCEEDED, FAILED, INTERRUPTED_OUTCOME, UNOBSERVED];

/// The evidence a task names: its result file, or a commit.
pub const EXPECTS: [&str; 2] = ["result", "commit"];

/// UTC, to the second, set by SQLite.
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

/// The owner of the grand Skipper's rows. A project Skipper's rows have its
/// project's name.
pub const GRAND: &str = "grand";

/// Where work stands. Never stored: the close stamp, the task states and the
/// panes tell it. An agent is on working work now; open work waits for the
/// person or for Skipper; finished work is closed.
pub const WORKING: &str = "working";
pub const OPEN: &str = "open";
pub const FINISHED: &str = "finished";

#[derive(Serialize, Clone)]
pub struct Row {
    pub id: i64,
    /// 8 hex characters, at least one a letter, so it never reads as an id.
    pub uid: String,
    /// `task`; `plan`: a row with no pane that groups tasks; or `handoff`: a
    /// grand Skipper's task sent to a project Skipper, whose own tasks go
    /// under it.
    pub kind: String,
    /// The plan's or the hand-off's uid.
    pub parent: Option<String>,
    /// The full session id. A plan has none.
    pub pane_id: Option<String>,
    /// The pane's generation at the send. See [`SessionInfo::generation`].
    pub pane_gen: Option<i64>,
    pub project: String,
    pub task: String,
    pub sent_at: String,
    pub state: String,
    pub result_path: Option<String>,
    /// Free text that names the work elsewhere. Skiff never reads it.
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub updated_at: String,
    /// The task type from `[skiff_agent.tasks]`. Skiff stores it and never acts on it.
    #[serde(rename = "type")]
    pub task_type: Option<String>,
    /// The daemon socket of the pane. A pane id means nothing on another socket.
    pub socket: Option<String>,
    /// When the person was told the result. `None`: not yet. Open work has none.
    pub reported_at: Option<String>,
    /// A short title, 3 to 6 words, for the app's panel. `None`: the panel
    /// takes one from the task text.
    pub title: Option<String>,
    /// When the person, or Skiff by [`auto_close`], closed the work. Only a
    /// work head has it: a plan, or a task with no plan. A task in a plan is
    /// closed with its plan. `None`: the work is open.
    pub closed_at: Option<String>,
    /// When skiff set the task done because its pane was gone: no session
    /// with its id on its daemon. `None`: the task did not close that way.
    pub gone_at: Option<String>,
    /// The coordinator whose row it is: [`GRAND`], or the project of a
    /// project Skipper. Only it, or the person, changes the row.
    pub owner: String,
    /// The row's work folder, which `skiff ledger add` made: everything for
    /// the task goes in it, the result too. `None`: a row from before work
    /// folders, whose result path stands alone.
    pub work_dir: Option<String>,
    /// When Settings › Disk use flushed the work folder. The row stays; the
    /// panel shows "Result flushed" in place of a missing result. A flush is
    /// the person's word on the row: it needs no report (see [`Row::settled`]).
    /// A state other than done clears it.
    pub flushed_at: Option<String>,
    /// How the task ended: one of [`OUTCOMES`]. Only a done task has one.
    pub outcome: Option<String>,
    /// The evidence the task should leave: one of [`EXPECTS`]. `skiff ledger
    /// update --state done` checks it. `None`: nothing is checked.
    pub expects: Option<String>,
    /// The commit the task names as its evidence, with `--expect commit`.
    pub commit_ref: Option<String>,
    /// A schedule's run: the schedule's uid. `None` for any other row, the
    /// agent step under a run included.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// [`WORKING`], [`OPEN`] or [`FINISHED`], for the whole work. Set by
    /// [`buckets`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bucket: Option<&'static str>,
    /// An agent is on this task now. Set by the caller from the sessions:
    /// see [`Row::agent_on_in`].
    #[serde(skip)]
    pub agent_on: bool,
    /// The socket is not this skiff's: no check of the pane was made.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
    /// The pane still exists. Absent when the daemon did not answer, and on a plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<bool>,
    /// The pane restarted since the send, so the task's process is gone.
    /// Absent when the daemon did not answer, and on a plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interrupted: Option<bool>,
}

impl Row {
    pub fn is_plan(&self) -> bool {
        self.kind == "plan"
    }

    pub fn is_handoff(&self) -> bool {
        self.kind == "handoff"
    }

    /// The row holds no work open: it is done, and it was reported or flushed,
    /// or skiff set it done because its session closed. A blocked, sent or
    /// pending row is never settled: when its session closes it becomes done
    /// first (see `skiff ledger`'s sweep).
    pub fn settled(&self) -> bool {
        self.state == "done" && (self.reported_at.is_some() || self.flushed_at.is_some() || self.gone_at.is_some())
    }

    /// It ended, and not well: a person should hear of it.
    pub fn ended_badly(&self) -> bool {
        matches!(self.outcome.as_deref(), Some(FAILED | UNOBSERVED | INTERRUPTED_OUTCOME))
    }

    /// The coordinator that owns the row, as a person reads it.
    pub fn owner_name(&self) -> String {
        owner_name(&self.owner)
    }

    /// The socket of a task sent on another daemon than `here`'s. Its pane
    /// cannot be checked from here: it is neither live nor gone.
    pub fn socket_other_than(&self, here: &Path) -> Option<&str> {
        self.socket.as_deref().filter(|s| !self.is_plan() && !state::same_socket(Path::new(s), here))
    }

    /// The task ran in `s`'s pane, and that pane now runs another program
    /// than at the send: a restore brought it back as a new shell. A row
    /// with no generation (from before version 2) is never interrupted.
    pub fn interrupted_in(&self, s: Option<&SessionInfo>) -> bool {
        matches!(self.state.as_str(), "sent" | "blocked")
            && self.pane_gen.is_some()
            && s.and_then(gen).is_some_and(|g| Some(g) != self.pane_gen)
    }

    /// The uid of the row above it: its plan's or its hand-off's, else its own.
    pub fn work(&self) -> &str {
        self.parent.as_deref().unwrap_or(&self.uid)
    }

    /// A sent task whose pane `s` still runs its program, and works or ended
    /// its turn: the result is on its way. A pane that waits for approval,
    /// exited, restarted or is gone needs the person instead.
    pub fn agent_on_in(&self, s: Option<&SessionInfo>) -> bool {
        self.state == "sent"
            && !self.interrupted_in(s)
            && s.is_some_and(|s| s.agent_exit.is_none() && matches!(s.state, SessionState::Working | SessionState::Idle))
    }

    /// The state as `ls` shows it.
    pub fn shown_state(&self) -> &str {
        if self.interrupted == Some(true) {
            INTERRUPTED
        } else if (self.gone_at.is_some() && self.state == "done") || (self.live == Some(false) && self.state != "done") {
            GONE
        } else {
            &self.state
        }
    }
}

/// "Admiral", "the <project> Skipper", or "the <fleet> Skipper" for
/// the owner `fleet:<fleet>`.
pub fn owner_name(owner: &str) -> String {
    match (owner, crate::skipper::scope_fleet(owner)) {
        (GRAND, _) => main_name(),
        (_, Some(fleet)) => format!("the {fleet} {}", skipper_name()),
        _ => format!("the {owner} {}", skipper_name()),
    }
}

/// The Skiff agent's name from `projects.toml`: "Admiral" by default.
pub fn main_name() -> String {
    crate::skipper::name(&skiff_core::config::load().unwrap_or_default())
}

/// The word for a Skipper from `projects.toml`: "Skipper" by default.
pub fn skipper_name() -> String {
    skiff_core::config::load().unwrap_or_default().skiff_agent.skipper_word()
}

/// Each row's work head: the row at the top of its parents. A hand-off in a
/// plan, and the tasks under it, belong to the plan's work. A parent not in
/// `rows` ends the climb.
pub fn heads(rows: &[Row]) -> std::collections::HashMap<String, String> {
    use std::collections::HashMap;
    let up: HashMap<&str, &str> = rows.iter().filter_map(|r| r.parent.as_deref().map(|p| (r.uid.as_str(), p))).collect();
    let known: std::collections::HashSet<&str> = rows.iter().map(|r| r.uid.as_str()).collect();
    rows.iter()
        .map(|r| {
            let mut at = r.uid.as_str();
            // Two steps at most: plan, hand-off, task. The bound stops a loop.
            for _ in 0..4 {
                match up.get(at) {
                    Some(p) if known.contains(p) => at = p,
                    _ => break,
                }
            }
            (r.uid.clone(), at.to_string())
        })
        .collect()
}

/// `SKIFF_LEDGER`, else `ledger.db` in the Skiff agent's folder: the
/// `[skiff_agent] folder` override, else `~/skiff-agent`, or the folder in
/// the socket's private state. A relative `SKIFF_LEDGER` is taken from the
/// working folder, so the ledger always has a folder: results, stamps and
/// rows all follow the one full path.
pub fn path() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("SKIFF_LEDGER") {
        return std::path::absolute(PathBuf::from(p)).context("SKIFF_LEDGER is not a usable path");
    }
    Ok(crate::skipper::configured(&skiff_core::config::load()?)?.join("ledger.db"))
}

/// The pane generation as the ledger stores it.
pub fn gen(s: &SessionInfo) -> Option<i64> {
    s.generation().and_then(|g| i64::try_from(g).ok())
}

/// The outbox: what the watcher has to tell each Skipper, kept in the
/// ledger so a watcher restart, a skiffd reload or a long wait loses none of
/// it and repeats none of it.
///
/// - A row with a `key` is a fact that is true now (a turn that ended, a
///   hand-off a Skipper reported). The watcher adds it when the fact becomes
///   true and removes it when the fact is no longer true. `(owner, key)` is
///   unique, so a fact is told once however often it is read.
/// - A row with no `key` is a note a command left, told once and removed.
/// - `delivered_at` is set when a turn started after the message that
///   carried the row, or when `skiff inbox` printed it. A row without it
///   still waits: it is queued.
/// - `inbox_only` keeps a notice with unconfirmed input available to
///   `skiff inbox` without typing it again, even across watcher restarts.
/// - `processed_at` is set by `skiff inbox ack`: the Skipper acted. A fact
///   that is no longer true needs no ack: its row goes.
/// - `repeats` counts how often a delivered row that is not processed went
///   in again, and `next_at` (Unix ms) is when it is due again.
/// - `escalated_at` marks an overdue notice until delivery or resolution.
/// - `told_gen` is the generation of the Skipper's session that took the
///   row. A Skipper of another generation lost it with its context.
///
/// [`outbox_ready`] makes the table and adds the columns after
/// `delivered_at` to an older file. An older `skiff` names its columns, so
/// it reads and writes the table as before.
pub const OUTBOX: &str = "
CREATE TABLE IF NOT EXISTS outbox (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  owner        TEXT NOT NULL,
  key          TEXT,
  text         TEXT NOT NULL,
  at           TEXT NOT NULL,
  delivered_at TEXT,
  processed_at TEXT,
  repeats      INTEGER,
  next_at      INTEGER,
  escalated_at TEXT,
  told_gen     INTEGER,
  inbox_only   INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS outbox_key ON outbox (owner, key) WHERE key IS NOT NULL;
";

/// The outbox columns that came after `delivered_at`, with their types.
const OUTBOX_ADDED: [(&str, &str); 6] =
    [("processed_at", "TEXT"), ("repeats", "INTEGER"), ("next_at", "INTEGER"), ("escalated_at", "TEXT"), ("told_gen", "INTEGER"), ("inbox_only", "INTEGER")];

/// Makes the outbox, and adds the newer columns to a table from before
/// them. One transaction, so two first opens at once add each column once.
pub fn outbox_ready(db: &Connection) -> Result<()> {
    db.execute_batch(OUTBOX)?;
    let missing = |db: &Connection| -> rusqlite::Result<Vec<(&str, &str)>> {
        let mut st = db.prepare("SELECT name FROM pragma_table_info('outbox')")?;
        let have: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(OUTBOX_ADDED.into_iter().filter(|(c, _)| !have.iter().any(|h| h == c)).collect())
    };
    if missing(db)?.is_empty() {
        return Ok(());
    }
    let tx = rusqlite::Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    for (name, kind) in missing(&tx)? {
        tx.execute_batch(&format!("ALTER TABLE outbox ADD COLUMN {name} {kind}"))?;
    }
    tx.commit()?;
    Ok(())
}

/// Opens the ledger to change it, for a writer outside `skiff ledger`: no
/// migration, no new file. Refuses a file older than [`VERSION`], as
/// [`open_read`] does.
pub fn open_write(file: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .with_context(|| format!("open {}", file.display()))?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    let n: i64 = db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name = 'reopened_at'", [], |r| r.get(0))?;
    if n == 0 {
        bail!("the ledger is older than version {VERSION}. Run any `skiff ledger` command to update it");
    }
    outbox_ready(&db)?;
    Ok(db)
}

/// Give a replacement Skipper its open notices with a fresh repeat schedule.
/// A watcher passes the current session generation to spare its own deliveries.
/// A new agent started in the same shell has lost even those, so pass None.
pub fn requeue_notices(db: &Connection, owner: &str, gen: Option<i64>) -> Result<usize> {
    Ok(db.execute(
        "UPDATE outbox SET at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), delivered_at = NULL, escalated_at = NULL, repeats = NULL, next_at = NULL, told_gen = NULL
         WHERE owner = ?1 AND delivered_at IS NOT NULL AND processed_at IS NULL AND (?2 IS NULL OR told_gen <> ?2)",
        params![owner, gen],
    )?)
}

/// The notes for `owner`, oldest first. No ledger yet gives none.
pub fn notes(file: &Path, owner: &str) -> Result<Vec<(i64, String)>> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let db = open_write(file)?;
    let mut st = db.prepare("SELECT id, text FROM outbox WHERE owner = ?1 AND key IS NULL AND delivered_at IS NULL ORDER BY id")?;
    let it = st.query_map([owner], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(it.collect::<rusqlite::Result<_>>()?)
}

/// Deletes the notes `ids`: their Skipper got them.
pub fn drop_notes(file: &Path, ids: &[i64]) -> Result<()> {
    let db = open_write(file)?;
    for id in ids {
        db.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Opens the ledger read-only, for a reader that must not change it: no
/// migration, no new file. A file without `tasks.reopened_at` (older than
/// [`VERSION`]) is refused: any `skiff ledger` command brings it up to date.
/// The columns decide, not `user_version`: an older skiff stamps its own
/// lower version on a file that has every column.
pub fn open_read(file: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .with_context(|| format!("open {}", file.display()))?;
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    let n: i64 = db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name = 'reopened_at'", [], |r| r.get(0))?;
    if n == 0 {
        bail!("the ledger is older than version {VERSION}. Run any `skiff ledger` command to update it");
    }
    Ok(db)
}

pub fn rows(db: &Connection, where_: &str, arg: Option<&dyn rusqlite::ToSql>) -> Result<Vec<Row>> {
    match arg {
        Some(a) => rows_with(db, where_, &[a]),
        None => rows_with(db, where_, &[]),
    }
}

/// The root of a ledger's paths: the folder that holds the ledger file,
/// which is the agent's folder (`[skiff_agent] folder`). `None` for a
/// ledger in memory.
pub fn root(db: &Connection) -> Option<PathBuf> {
    db.path().filter(|p| !p.is_empty()).and_then(|p| Path::new(p).parent()).map(Path::to_path_buf)
}

/// A path as the ledger stores it: relative to `root` when it lies inside
/// it, else as written. So the agent's folder can move and its rows go
/// with it.
pub fn stored(root: Option<&Path>, path: &str) -> String {
    match root.and_then(|r| Path::new(path).strip_prefix(r).ok()) {
        Some(rel) if !rel.as_os_str().is_empty() => rel.display().to_string(),
        _ => path.to_string(),
    }
}

/// A stored path as a full path: a relative path joins `root`, an absolute
/// path is used as written. Rows from before relative paths have absolute
/// paths.
pub fn full(root: Option<&Path>, path: Option<String>) -> Option<String> {
    match (root, path) {
        (Some(r), Some(p)) if Path::new(&p).is_relative() => Some(r.join(p).display().to_string()),
        (_, p) => p,
    }
}

/// [`rows`] with any number of parameters. The paths of each row are full
/// paths (see [`full`]).
pub fn rows_with(db: &Connection, where_: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Row>> {
    let sql = format!("SELECT {COLUMNS}, {}, {}, {} FROM tasks {where_} ORDER BY id", columns_11(db)?, columns_12(db)?, columns_14(db)?);
    let mut st = db.prepare(&sql)?;
    let root = root(db);
    let root = root.as_deref();
    let map = |r: &rusqlite::Row| {
        Ok(Row {
            id: r.get(0)?,
            uid: r.get(1)?,
            kind: r.get(2)?,
            parent: r.get(3)?,
            pane_id: r.get(4)?,
            pane_gen: r.get(5)?,
            project: r.get(6)?,
            task: r.get(7)?,
            sent_at: r.get(8)?,
            state: r.get(9)?,
            result_path: full(root, r.get(10)?),
            reference: r.get(11)?,
            updated_at: r.get(12)?,
            task_type: r.get(13)?,
            socket: r.get(14)?,
            reported_at: r.get(15)?,
            title: r.get(16)?,
            closed_at: r.get(17)?,
            gone_at: r.get(18)?,
            owner: r.get(19)?,
            work_dir: full(root, r.get(20)?),
            flushed_at: r.get(21)?,
            outcome: r.get(22)?,
            expects: r.get(23)?,
            commit_ref: r.get(24)?,
            schedule: r.get(25)?,
            bucket: None,
            agent_on: false,
            elsewhere: false,
            live: None,
            interrupted: None,
        })
    };
    let out = st.query_map(args, map)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(out)
}

/// The one line for the grand Skipper's watcher when `rows` of the work head
/// `head` close with no report.
pub fn untold_note(head: &Row, rows: &[&Row]) -> String {
    let named: Vec<String> = rows
        .iter()
        .map(|r| {
            let kind: &str = if r.is_handoff() { "hand-off" } else { &r.kind };
            let title = r.title.as_deref().map(|t| format!(" ({t})")).unwrap_or_default();
            format!("{kind} {}{title} {}", r.uid, r.outcome.as_deref().unwrap_or_default())
        })
        .collect();
    format!("Closed {} {} with no report: {}. Tell the person. Read a row with skiff ledger show UID.", head.kind, head.uid, named.join(", "))
}

/// Leaves `text` for the grand Skipper's watcher. Run [`OUTBOX`] first.
pub fn add_note(db: &Connection, text: &str) -> Result<()> {
    add_note_for(db, GRAND, text)
}

/// Leaves `text` for the watcher of `owner`'s Skipper: a note in the
/// outbox, which goes in the next `[watch]` message. Run [`OUTBOX`] first.
pub fn add_note_for(db: &Connection, owner: &str, text: &str) -> Result<()> {
    db.execute(&format!("INSERT INTO outbox (owner, text, at) VALUES (?1, ?2, {NOW})"), params![owner, text])?;
    Ok(())
}

/// The Skipper sessions a takeover took the rows of. A takeover writes its
/// row in the transaction that moves the rows, so a write that passed
/// [`guard_writer`] before the takeover, and comes after it, is refused.
pub const TAKEN_OVER: &str = "
CREATE TABLE IF NOT EXISTS taken_over (
  session TEXT PRIMARY KEY,
  owner   TEXT NOT NULL,
  at      TEXT NOT NULL
);
";

/// Records, in the transaction that moves its rows, that the rows of the
/// Skipper session `session` went to `owner`.
pub fn record_taken_over(tx: &Connection, session: &str, owner: &str) -> Result<()> {
    tx.execute_batch(TAKEN_OVER)?;
    tx.execute(&format!("INSERT OR REPLACE INTO taken_over (session, owner, at) VALUES (?1, ?2, {NOW})"), params![session, owner])?;
    Ok(())
}

/// The refusal a taken-over Skipper's write gets from the fence.
pub const TAKEN_OVER_REFUSAL: &str = "this Skipper was taken over. This session ends when it is idle. Nothing changed";

/// Fences the writes of the Skipper session `session` on `db`: from now
/// on, each change to a task row on this connection checks, in its own
/// transaction, that no takeover took this session's rows, and fails if
/// one did.
pub fn guard_writer(db: &Connection, session: &str) -> Result<()> {
    db.execute_batch(TAKEN_OVER)?;
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS writer (session TEXT NOT NULL); DELETE FROM temp.writer;")?;
    db.execute("INSERT INTO temp.writer (session) VALUES (?1)", [session])?;
    for op in ["INSERT", "UPDATE", "DELETE"] {
        db.execute_batch(&format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS taken_over_{op} BEFORE {op} ON main.tasks
             WHEN EXISTS (SELECT 1 FROM taken_over t JOIN writer w ON t.session = w.session)
             BEGIN SELECT RAISE(ABORT, '{TAKEN_OVER_REFUSAL}'); END;"
        ))?;
    }
    Ok(())
}

/// The hand-offs with a task under them, a plan's in them included. Such a
/// hand-off holds its work open until its Skipper reports it, or until skiff
/// sets it done because the Skipper's session closed. Between its tasks the
/// Skipper may still add more. Then it follows its tasks.
pub fn handoffs_with_tasks(rows: &[Row]) -> std::collections::HashSet<&str> {
    let by: std::collections::HashMap<&str, &Row> = rows.iter().map(|r| (r.uid.as_str(), r)).collect();
    let above = |r: &Row| r.parent.as_deref().and_then(|p| by.get(p).copied());
    let mut out = std::collections::HashSet::new();
    for t in rows.iter().filter(|r| r.kind == "task") {
        let Some(p) = above(t) else { continue };
        let h = if p.is_plan() { above(p) } else { Some(p) };
        if let Some(h) = h.filter(|h| h.is_handoff()) {
            out.insert(h.uid.as_str());
        }
    }
    out
}

/// The row keeps its work open. `with_tasks`: from [`handoffs_with_tasks`].
/// A hand-off with tasks holds it while it is not done; any other row, while
/// it is not settled.
pub fn holds_open(r: &Row, with_tasks: &std::collections::HashSet<&str>) -> bool {
    if r.is_plan() {
        false
    } else if with_tasks.contains(r.uid.as_str()) {
        r.state != "done"
    } else {
        !r.settled()
    }
}

/// Closes each open work item that no row holds open (see [`holds_open`]): a
/// plan's tasks, a hand-off and its tasks, or a lone task. A plan with no task
/// stays open, as does work with `reopened_at`. As `ledger close` does, it
/// stamps `reported_at` on the rows not yet reported. A hand-off that is not
/// done becomes done, `unobserved`: closed work has no open row. A done hand-off
/// nobody reported keeps no stamp: the watcher tells the grand Skipper to read
/// its result. A row that ended badly among those it stamps leaves one note
/// for that watcher, in the same transaction. The stamp keeps a later close
/// from naming it again. Returns the work heads it closed.
pub fn auto_close(db: &mut Connection) -> Result<Vec<Row>> {
    use std::collections::{BTreeMap, HashSet};
    db.execute_batch(OUTBOX)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let all = rows(&tx, "", None)?;
    let held: HashSet<String> = {
        let mut st = tx.prepare("SELECT uid FROM tasks WHERE reopened_at IS NOT NULL")?;
        let out = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?;
        out
    };
    let head = heads(&all);
    let with_tasks = handoffs_with_tasks(&all);
    // Each work head with its tasks and hand-offs. A plan row's own state does not count.
    let mut work: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for r in all.iter().filter(|r| !r.is_plan()) {
        work.entry(head[&r.uid].as_str()).or_default().push(r);
    }
    let mut out = Vec::new();
    for (h, members) in work {
        let Some(r) = all.iter().find(|r| r.uid == h) else { continue };
        if r.closed_at.is_some() || held.contains(h) || members.iter().any(|m| holds_open(m, &with_tasks)) {
            continue;
        }
        let mut untold = Vec::new();
        for m in &members {
            let mut m = (*m).clone();
            if m.state != "done" {
                tx.execute(&format!("UPDATE tasks SET state = 'done', outcome = ?2, updated_at = {NOW} WHERE id = ?1"), params![m.id, UNOBSERVED])?;
                m.state = "done".into();
                m.outcome = Some(UNOBSERVED.into());
            } else if with_tasks.contains(m.uid.as_str()) && !m.settled() {
                continue;
            }
            if m.reported_at.is_none() {
                tx.execute(&format!("UPDATE tasks SET reported_at = {NOW} WHERE id = ?1"), [m.id])?;
                if m.ended_badly() {
                    untold.push(m);
                }
            }
        }
        if !untold.is_empty() {
            add_note(&tx, &untold_note(r, &untold.iter().collect::<Vec<_>>()))?;
        }
        if tx.execute(&format!("UPDATE tasks SET closed_at = {NOW} WHERE id = ?1 AND closed_at IS NULL"), [r.id])? == 1 {
            out.push(r.clone());
        }
    }
    tx.commit()?;
    Ok(out)
}

/// Finished in the app's Ledger panel shows this many closed items, newest
/// first. Keep in step with `KEEP` in `apps/desktop/src/workspace/ledger.ts`.
pub const PANEL_KEEP: i64 = 100;

/// The rows the panel shows: all work not closed, and the last
/// [`PANEL_KEEP`] closed work heads with their tasks, a hand-off's tasks
/// included. Older closed work stays in the file. The head of a hand-off's
/// task is two steps up. A schedule's runs show in the Schedules tab, not
/// here: [`panel`] leaves them out, and the agent steps of closed runs.
const PANEL: &str = "WHERE coalesce((SELECT h.parent FROM tasks h WHERE h.uid = tasks.parent), parent, uid) NOT IN (SELECT uid FROM tasks WHERE closed_at IS NOT NULL) \
     OR coalesce((SELECT h.parent FROM tasks h WHERE h.uid = tasks.parent), parent, uid) IN (SELECT uid FROM tasks WHERE closed_at IS NOT NULL ORDER BY closed_at DESC, id DESC LIMIT ?1)";

/// The panel's rows from `file`, oldest first, plans rolled up. No file
/// gives none; nothing is made or migrated.
pub fn panel(file: &Path) -> Result<Vec<Row>> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let db = open_read(file)?;
    let filter = if columns_14(&db)? == "schedule" {
        PANEL
            .replacen("WHERE ", "WHERE schedule IS NULL AND (", 1)
            .replace("WHERE closed_at IS NOT NULL ORDER BY", "WHERE closed_at IS NOT NULL AND schedule IS NULL ORDER BY")
            + ")"
    } else {
        PANEL.to_string()
    };
    let mut rows = rows(&db, &filter, Some(&PANEL_KEEP))?;
    roll_up(&mut rows);
    Ok(rows)
}

/// The work heads whose time overlaps a window: sent at or before its end
/// (`?2`) and not closed before its start (`?1`), the newest `?3`.
const SPAN: &str = "WHERE coalesce((SELECT h.parent FROM tasks h WHERE h.uid = tasks.parent), parent, uid) IN (SELECT uid FROM tasks WHERE parent IS NULL \
     AND sent_at <= strftime('%Y-%m-%dT%H:%M:%SZ', ?2 / 1000, 'unixepoch') AND (closed_at IS NULL OR closed_at >= strftime('%Y-%m-%dT%H:%M:%SZ', ?1 / 1000, 'unixepoch')) \
     ORDER BY sent_at DESC, id DESC LIMIT ?3)";

/// The rows of the work whose time overlaps `[from, to]` (Unix ms), as the
/// Recorder draws it: at most `heads` work heads, the newest, each with its
/// tasks, a hand-off's tasks included, oldest first, plans rolled up. A
/// schedule's runs are left out, as in [`panel`]. No file gives none.
pub fn span(file: &Path, from: u64, to: u64, heads: i64) -> Result<Vec<Row>> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let db = open_read(file)?;
    let filter = if columns_14(&db)? == "schedule" {
        SPAN.replacen("WHERE ", "WHERE schedule IS NULL AND (", 1).replace("WHERE parent IS NULL", "WHERE parent IS NULL AND schedule IS NULL") + ")"
    } else {
        SPAN.to_string()
    };
    let (from, to) = (from.min(i64::MAX as u64) as i64, to.min(i64::MAX as u64) as i64);
    let mut rows = rows_with(&db, &filter, &[&from, &to, &heads])?;
    roll_up(&mut rows);
    Ok(rows)
}

/// How many times the ledger sent each task's text into a pane: the
/// `deliveries` rows of kind `send`, by task uid, read-only. A file with no
/// `deliveries` table (older than version 13) gives none.
pub fn send_counts(file: &Path) -> Result<std::collections::HashMap<String, u32>> {
    let mut out = std::collections::HashMap::new();
    if !file.exists() {
        return Ok(out);
    }
    let db = open_read(file)?;
    let has: i64 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'deliveries'", [], |r| r.get(0))?;
    if has == 0 {
        return Ok(out);
    }
    let mut st = db.prepare("SELECT task, count(*) FROM deliveries WHERE kind = 'send' GROUP BY task")?;
    for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))? {
        let (task, n) = row?;
        out.insert(task, n);
    }
    Ok(out)
}

/// One row by its uid, read-only. `None` when no row has it.
pub fn by_uid(file: &Path, uid: &str) -> Result<Option<Row>> {
    if !file.exists() {
        return Ok(None);
    }
    let db = open_read(file)?;
    Ok(rows(&db, "WHERE uid = ?1", Some(&uid))?.into_iter().next())
}

/// Where a result may be read: below the folder that holds `ledger`, where
/// `skiff ledger` puts results, as [`files::hold_beneath`] allows. With
/// `home`, on the person's own computer, it may also be anywhere under that
/// folder: a Skipper records a repo path when its pane cannot write outside
/// its repo. Answers the held folder, its path and the result relative to
/// it. A ledger with no folder of its own serves no result: never the root
/// in its place. A path that is refused is [`files::Refused::Missing`].
pub fn result_file(ledger: &Path, result: &str, home: Option<&Path>) -> Result<(git::Root, PathBuf, String)> {
    let folder = ledger
        .parent()
        .filter(|f| f.is_absolute() && f.parent().is_some())
        .ok_or_else(|| files::Refused::Missing(format!("{} has no folder to hold results", ledger.display())))?
        .to_path_buf();
    match files::hold_beneath(&folder, Path::new(result)) {
        Ok((root, rel)) => Ok((root, folder, rel)),
        Err(e) => {
            let Some(home) = home.filter(|h| h.is_absolute() && h.parent().is_some()) else { return Err(e) };
            let (root, rel) = files::hold_beneath(home, Path::new(result))?;
            Ok((root, home.to_path_buf(), rel))
        }
    }
}

/// The result of the row `uid` in this computer's own ledger `file`, as the
/// full path of a file that passed every check of a result read. For an
/// opener on this computer only: the path never goes to another one.
pub fn result_here(file: &Path, uid: &str, home: Option<&Path>) -> Result<PathBuf> {
    let none = || files::Refused::Missing(format!("row {uid} has no result to open"));
    let result = by_uid(file, uid)?.and_then(|r| r.result_path).ok_or_else(none)?;
    let (root, folder, rel) = result_file(file, &result, home)?;
    files::reveal_in(&root, &folder, &rel)
}

/// The columns of a task's image in the journal: every column of `tasks`.
const IMAGE: &[&str] = &[
    "uid", "kind", "parent", "pane_id", "pane_gen", "project", "task", "sent_at", "state", "result_path", "ref", "updated_at", "type", "socket", "reported_at", "title", "closed_at",
    "gone_at", "owner", "reopened_at", "work_dir", "flushed_at", "outcome", "expects", "commit_ref", "schedule",
];

/// The journal (#319): one row for each row of `tasks` that is added,
/// changed or deleted, written by a trigger in the same transaction as the
/// change. So a write from any `skiff`, of any version, or by hand in
/// `sqlite3`, is in it. A row another trigger changes gets its own row. The
/// journal records the change and names nothing: `before` and `after` are
/// the row's images, and a reader compares them. skiffd reads it and makes
/// one `task.changed` event of each row, with `id` as the event's id.
pub fn journal_sql() -> String {
    let image = |row: &str| format!("json_object({})", IMAGE.iter().map(|c| format!("'{c}', {row}.{c}")).collect::<Vec<_>>().join(", "));
    let (old, new) = (image("OLD"), image("NEW"));
    let row = |op: &str, uid: &str, before: &str, after: &str| {
        format!("INSERT INTO journal (id, at, op, uid, before, after) VALUES (lower(hex(randomblob(16))), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), '{op}', {uid}, {before}, {after});")
    };
    format!(
        "CREATE TABLE IF NOT EXISTS journal (n INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, at TEXT NOT NULL,
                      op TEXT NOT NULL, uid TEXT, before TEXT, after TEXT);
CREATE TRIGGER IF NOT EXISTS journal_insert AFTER INSERT ON tasks BEGIN {} END;
CREATE TRIGGER IF NOT EXISTS journal_update AFTER UPDATE ON tasks WHEN {old} IS NOT {new} BEGIN {} END;
CREATE TRIGGER IF NOT EXISTS journal_delete AFTER DELETE ON tasks BEGIN {} END;",
        row("insert", "NEW.uid", "NULL", &new),
        row("update", "NEW.uid", &old, &new),
        row("delete", "OLD.uid", &old, "NULL"),
    )
}

/// A journal row older than this goes. Age is the only rule.
pub const JOURNAL_DAYS: u32 = 30;

/// Deletes the journal rows older than [`JOURNAL_DAYS`]. A file with no
/// journal has none to delete.
pub fn prune_journal(db: &Connection) -> Result<usize> {
    let has: i64 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'journal'", [], |r| r.get(0))?;
    if has == 0 {
        return Ok(0);
    }
    Ok(db.execute("DELETE FROM journal WHERE at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?1)", [format!("-{JOURNAL_DAYS} days")])?)
}

/// Stamp the ledger path, its file identity and times, and any nonempty WAL.
/// Opening and closing an idle WAL leaves the stamp unchanged.
pub fn stamp(file: &Path) -> String {
    use std::hash::{Hash, Hasher};
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut h);
    let mut wal = file.as_os_str().to_owned();
    wal.push("-wal");
    for (f, is_wal) in [(file, false), (Path::new(&wal), true)] {
        let m = std::fs::metadata(f).ok().filter(|m| !is_wal || m.len() > 0);
        let modified = m.as_ref().and_then(|m| m.modified().ok());
        (m.as_ref().map(|m| m.len()), modified).hash(&mut h);
        #[cfg(unix)]
        m.map(|m| ((!is_wal).then(|| m.ino()), m.ctime(), m.ctime_nsec())).hash(&mut h);
    }
    format!("{:016x}", h.finish())
}

/// A plan's state from its tasks in `rows`: `done` once every task is done,
/// `sent` while one is open. `None` for a plan with no task: its own state
/// stands.
pub fn plan_state(uid: &str, rows: &[Row]) -> Option<&'static str> {
    let mut tasks = rows.iter().filter(|r| r.parent.as_deref() == Some(uid)).peekable();
    tasks.peek()?;
    Some(if tasks.all(|t| t.state == "done") { "done" } else { "sent" })
}

/// Sets each plan in `rows` to the state its tasks give it. Never stored.
pub fn roll_up(rows: &mut [Row]) {
    let states: Vec<Option<&str>> = rows.iter().map(|r| if r.is_plan() { plan_state(&r.uid, rows) } else { None }).collect();
    for (r, st) in rows.iter_mut().zip(states) {
        if let Some(st) = st {
            r.state = st.to_string();
        }
    }
}

/// Sets each row's bucket from its work: [`FINISHED`] once the work head is
/// closed, else [`WORKING`] while an agent is on one of its tasks, else
/// [`OPEN`]. Set `agent_on` first.
pub fn buckets(rows: &mut [Row]) {
    use std::collections::HashSet;
    let head = heads(rows);
    let closed: HashSet<String> = rows.iter().filter(|r| r.closed_at.is_some()).map(|r| r.uid.clone()).collect();
    let working: HashSet<String> = rows.iter().filter(|r| r.agent_on).map(|r| head[&r.uid].clone()).collect();
    for r in rows.iter_mut() {
        let h = &head[&r.uid];
        r.bucket = Some(if closed.contains(h) {
            FINISHED
        } else if working.contains(h) {
            WORKING
        } else {
            OPEN
        });
    }
}

/// The session a stored pane id names in `all`: the same id, else the one
/// session it is a prefix of.
pub fn session_of<'a>(all: &'a [SessionInfo], p: &str) -> Option<&'a SessionInfo> {
    all.iter().find(|s| s.id == p).or_else(|| {
        let mut found = all.iter().filter(|s| s.id.starts_with(p));
        found.next().filter(|_| found.next().is_none())
    })
}

/// The session the stored pane id `p` named has closed: `all`, a full list
/// from its daemon, has none it could name, or each one it could name has
/// exited. skiffd sets `SessionState::Done` only when it reaped the process,
/// and it never leaves it. An idle pane, or a pane restored under the old id,
/// is a live session.
pub fn session_closed(all: &[SessionInfo], p: &str) -> bool {
    all.iter().filter(|s| s.id.starts_with(p)).all(|s| s.state == SessionState::Done)
}

/// Fills in `live`, `interrupted` and `agent_on` from the sessions `all`,
/// when the daemon answered, then each row's bucket. A task of another
/// socket is marked `elsewhere` and not checked. A sent task that cannot be
/// checked counts as worked on. `skiff ledger ls` and the app's panel both
/// file rows by it.
pub fn mark_live(socket: &Path, all: Option<&[SessionInfo]>, rows: &mut [Row]) {
    for r in rows.iter_mut() {
        r.elsewhere = r.socket_other_than(socket).is_some();
        r.agent_on = !r.is_plan() && r.state == "sent";
    }
    if let Some(all) = all {
        for r in rows.iter_mut().filter(|r| !r.is_plan() && !r.elsewhere) {
            let s = r.pane_id.as_deref().and_then(|p| session_of(all, p));
            r.live = Some(s.is_some());
            r.interrupted = Some(r.interrupted_in(s));
            r.agent_on = r.agent_on_in(s);
        }
    }
    buckets(rows);
}

#[cfg(test)]
mod tests {

    #[test]
    fn stamp_ignores_an_empty_wal() {
        let dir = std::env::temp_dir().join(format!("skiff-empty-wal-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let db = dir.join("custom.db");
        let wal = dir.join("custom.db-wal");
        std::fs::write(&db, b"main").unwrap();
        let baseline = stamp(&db);
        std::fs::write(&wal, []).unwrap();
        assert_eq!(stamp(&db), baseline);
        std::fs::write(&wal, b"transaction").unwrap();
        assert_ne!(stamp(&db), baseline);
        std::fs::remove_file(wal).unwrap();
        assert_eq!(stamp(&db), baseline);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #288: a path in the agent's folder is stored relative to it and read
    /// back full under the folder's new place; one outside stays as written.
    #[test]
    fn paths_in_the_folder_are_stored_relative_and_read_back_full() {
        let (old, new) = (std::path::Path::new("/a/skiff-agent"), std::path::Path::new("/b/skiff-agent"));
        let rel = stored(Some(old), "/a/skiff-agent/results/x1-t/result.md");
        assert_eq!(rel, "results/x1-t/result.md");
        assert_eq!(full(Some(new), Some(rel)).as_deref(), Some("/b/skiff-agent/results/x1-t/result.md"));
        assert_eq!(stored(Some(old), "/elsewhere/r.md"), "/elsewhere/r.md");
        assert_eq!(full(Some(new), Some("/elsewhere/r.md".into())).as_deref(), Some("/elsewhere/r.md"));
    }
    use super::*;

    #[test]
    fn a_reader_goes_by_the_columns_and_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("skiff-ledger-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ledger.db");
        // Version 9: no reopened_at. Refused.
        let db = Connection::open(&file).unwrap();
        db.execute_batch("CREATE TABLE tasks (id INTEGER PRIMARY KEY, uid TEXT, socket TEXT, reported_at TEXT, title TEXT, closed_at TEXT, gone_at TEXT); PRAGMA user_version = 8;").unwrap();
        assert!(open_read(&file).unwrap_err().to_string().contains("skiff ledger"));
        drop(db);
        std::fs::remove_file(&file).unwrap();
        // Every column, stamped down to 3 by an older skiff. Read.
        let db = Connection::open(&file).unwrap();
        db.execute_batch(&format!(
            "CREATE TABLE tasks (id INTEGER PRIMARY KEY, uid TEXT, kind TEXT, parent TEXT, pane_id TEXT, pane_gen INTEGER, project TEXT,
               task TEXT, sent_at TEXT, state TEXT, result_path TEXT, ref TEXT, updated_at TEXT, type TEXT, socket TEXT, reported_at TEXT, title TEXT, closed_at TEXT, gone_at TEXT, owner TEXT NOT NULL DEFAULT 'grand', reopened_at TEXT);
             INSERT INTO tasks (uid, kind, project, task, sent_at, state, updated_at) VALUES ('a1b2c3d4', 'plan', '', 'p', 'x', 'sent', 'x');
             INSERT INTO tasks (uid, kind, parent, project, task, sent_at, state, updated_at) VALUES ('e5f6a7b8', 'task', 'a1b2c3d4', '', 't', 'x', 'done', 'x');
             PRAGMA user_version = {};",
            3
        ))
        .unwrap();
        let r = open_read(&file).unwrap();
        let mut list = rows(&r, "", None).unwrap();
        roll_up(&mut list);
        assert_eq!(list.iter().map(|r| r.state.as_str()).collect::<Vec<_>>(), ["done", "done"]);
        assert!(r.execute("DELETE FROM tasks", []).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #307: one prune rule for `skiff ledger prune` and Disk use. Work goes
    /// with its tasks once its head closed long enough ago; open and recent
    /// work stays; `owns` limits an agent to its own rows; a dry run deletes
    /// nothing and names the rows that a run then removes.
    #[test]
    fn the_shared_prune_rule_takes_old_closed_work_for_its_owner_only() {
        let dir = std::env::temp_dir().join(format!("skiff-ledger-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut db = Connection::open(dir.join("ledger.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE tasks (id INTEGER PRIMARY KEY, uid TEXT, kind TEXT, parent TEXT, pane_id TEXT, pane_gen INTEGER, project TEXT,
               task TEXT, sent_at TEXT, state TEXT, result_path TEXT, ref TEXT, updated_at TEXT, type TEXT, socket TEXT, reported_at TEXT, title TEXT, closed_at TEXT, gone_at TEXT, owner TEXT NOT NULL DEFAULT 'grand', reopened_at TEXT);
             INSERT INTO tasks (uid, kind, project, task, sent_at, state, updated_at, closed_at) VALUES ('p0000aaa', 'plan', '', 'p', 'x', 'done', 'x', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-10 days'));
             INSERT INTO tasks (uid, kind, parent, project, task, sent_at, state, updated_at) VALUES ('t0000aaa', 'task', 'p0000aaa', '', 't', 'x', 'done', 'x');
             INSERT INTO tasks (uid, kind, project, task, sent_at, state, updated_at, closed_at, owner) VALUES ('q0000aaa', 'task', 'atlas', 'q', 'x', 'done', 'x', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-10 days'), 'atlas');
             INSERT INTO tasks (uid, kind, project, task, sent_at, state, updated_at, closed_at) VALUES ('r0000aaa', 'task', '', 'r', 'x', 'done', 'x', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 hours'));
             INSERT INTO tasks (uid, kind, project, task, sent_at, state, updated_at) VALUES ('o0000aaa', 'task', '', 'o', 'x', 'sent', 'x');",
        )
        .unwrap();
        let uids = |v: Vec<Row>| { let mut u: Vec<String> = v.into_iter().map(|r| r.uid).collect(); u.sort(); u };
        let week = 7 * 86_400;
        assert_eq!(uids(prune_closed(&mut db, |_| true, week, false).unwrap()), ["p0000aaa", "q0000aaa", "t0000aaa"]);
        // An agent's prune takes only its own work, with the tasks under it.
        assert_eq!(uids(prune_closed(&mut db, |r| r.owner == GRAND, week, false).unwrap()), ["p0000aaa", "t0000aaa"]);
        assert_eq!(work_counts(&dir.join("ledger.db")).unwrap(), (1, 4));
        assert_eq!(uids(prune_closed(&mut db, |_| true, week, true).unwrap()), ["p0000aaa", "q0000aaa", "t0000aaa"]);
        let left: Vec<String> = rows(&db, "", None).unwrap().into_iter().map(|r| r.uid).collect();
        assert_eq!(left, ["r0000aaa", "o0000aaa"]);
        // Any age: every closed row, never the open one.
        assert_eq!(uids(prune_closed(&mut db, |_| true, 0, true).unwrap()), ["r0000aaa"]);
        assert_eq!(work_counts(&dir.join("ledger.db")).unwrap(), (1, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #308: the Recorder reads the work of its window, not the panel's last
    /// 100 closed heads. The first of 101 plans closed in one day stays.
    #[test]
    fn the_span_holds_work_the_panel_no_longer_keeps() {
        let dir = std::env::temp_dir().join(format!("skiff-ledger-span-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ledger.db");
        let db = Connection::open(&file).unwrap();
        db.execute_batch(
            "CREATE TABLE tasks (id INTEGER PRIMARY KEY, uid TEXT, kind TEXT, parent TEXT, pane_id TEXT, pane_gen INTEGER, project TEXT,
               task TEXT, sent_at TEXT, state TEXT, result_path TEXT, ref TEXT, updated_at TEXT, type TEXT, socket TEXT, reported_at TEXT, title TEXT, closed_at TEXT, gone_at TEXT, owner TEXT NOT NULL DEFAULT 'grand', reopened_at TEXT);",
        )
        .unwrap();
        // 2026-11-29: plan n is sent n minutes after midnight UTC and closed 30 s later, with one task.
        for n in 0..101 {
            let (sent, closed) = (format!("2026-11-29T{:02}:{:02}:00Z", n / 60, n % 60), format!("2026-11-29T{:02}:{:02}:30Z", n / 60, n % 60));
            db.execute(
                "INSERT INTO tasks (uid, kind, project, task, sent_at, state, updated_at, closed_at) VALUES (?1, 'plan', '', 'p', ?2, 'done', ?3, ?3)",
                params![format!("p{n:03}"), sent, closed],
            )
            .unwrap();
            db.execute(
                "INSERT INTO tasks (uid, kind, parent, project, task, sent_at, state, updated_at) VALUES (?1, 'task', ?2, '', 't', ?3, 'done', ?4)",
                params![format!("t{n:03}"), format!("p{n:03}"), sent, closed],
            )
            .unwrap();
        }
        drop(db);
        let uids = |rows: &[Row]| rows.iter().map(|r| r.uid.clone()).collect::<Vec<_>>();
        assert!(!uids(&panel(&file).unwrap()).contains(&"t000".to_string()), "the panel keeps the last 100");
        // 00:00 to 00:01 UTC on that day.
        let from = 1_795_910_400_000u64;
        let got = uids(&span(&file, from, from + 60_000, 2_000).unwrap());
        assert_eq!(got, ["p000", "t000", "p001", "t001"]);
        assert_eq!(span(&file, from, from + 3 * 3600_000, 5).unwrap().iter().filter(|r| r.is_plan()).count(), 5, "at most `heads`");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

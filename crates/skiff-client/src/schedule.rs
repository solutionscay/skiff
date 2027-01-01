//! The read side of schedules (#262): a schedule is a row of the ledger's
//! `schedules` table, and each run is an ordinary `tasks` row with the
//! schedule's uid in `tasks.schedule`. The agent step is a child row of the
//! run. `skiff schedule` writes them; the CLI, `skiff-host` and the app read
//! them with this code.

pub mod cron;
pub mod when;

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use skiff_core::session::{SessionInfo, SessionState};

use crate::ledger::{rows_with, session_of, Row, FAILED};
pub use when::When;

/// The table, as `skiff schedule` makes it. Ledger version 14 made it with a
/// `text` column; version 15 moved each prompt to its file (see [`prompt_file`]).
pub const SCHEDULES: &str = "
CREATE TABLE IF NOT EXISTS schedules (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  uid          TEXT NOT NULL UNIQUE,
  name         TEXT NOT NULL UNIQUE,
  cron         TEXT NOT NULL,
  command      TEXT,
  timeout      INTEGER,
  gate         TEXT CHECK (gate IN ('always', 'on-fail', 'on-output')),
  target       TEXT CHECK (target IN ('type', 'pane', 'skipper')),
  project      TEXT,
  type         TEXT,
  pane         TEXT,
  owner        TEXT,
  paused_at    TEXT,
  created_at   TEXT NOT NULL,
  next_at      TEXT,
  skipped      INTEGER NOT NULL DEFAULT 0,
  last_skip_at TEXT,
  continuous INTEGER NOT NULL DEFAULT 0,
  max_runs INTEGER CHECK (max_runs > 0),
  goal_check TEXT,
  run_count INTEGER NOT NULL DEFAULT 0,
  stop_reason TEXT,
  last_check TEXT,
  failures INTEGER NOT NULL DEFAULT 0,
  active_run TEXT,
  phase TEXT,
  worker INTEGER,
  turn_seq INTEGER,
  report INTEGER NOT NULL DEFAULT 1
);
";

/// The command's time limit when none is set, in seconds.
pub const TIMEOUT: i64 = 600;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Schedule {
    pub id: i64,
    pub uid: String,
    pub name: String,
    pub cron: String,
    pub continuous: bool,
    pub max_runs: Option<i64>,
    pub goal_check: Option<String>,
    pub run_count: i64,
    pub stop_reason: Option<String>,
    pub last_check: Option<String>,
    /// Admiral hears of each run and reports it. `false`: only of a run that
    /// did not succeed. A run that succeeds closes reported.
    pub report: bool,
    /// Run by skiffd in the project folder. `None`: prompt only.
    pub command: Option<String>,
    /// Seconds, for the command. `None`: [`TIMEOUT`].
    pub timeout: Option<i64>,
    /// `always`, `on-fail` or `on-output`: whether the agent step runs after
    /// the command. `None`: always.
    pub gate: Option<String>,
    /// `type`, `pane` or `skipper`. `None`: command only.
    pub target: Option<String>,
    pub project: Option<String>,
    #[serde(rename = "type")]
    pub task_type: Option<String>,
    pub pane: Option<String>,
    /// `grand` or a project, for a Skipper target.
    pub owner: Option<String>,
    pub paused_at: Option<String>,
    pub created_at: String,
    /// Set by the scheduler: the next run, UTC.
    pub next_at: Option<String>,
    /// Runs skipped while busy or waiting for approval.
    pub skipped: i64,
    pub last_skip_at: Option<String>,
}

const COLUMNS: &str = "id, uid, name, cron, command, timeout, gate, target, project, type, pane, owner, paused_at, created_at, next_at, skipped, last_skip_at";

/// The CLI adds the rules and checkpoints together. Check the columns, since
/// an older CLI can stamp a lower user_version on a current ledger.
fn has_rules(db: &Connection) -> Result<bool> {
    let n: i64 = db.query_row("SELECT count(*) FROM pragma_table_info('schedules')
        WHERE name IN ('continuous','max_runs','goal_check','run_count','stop_reason','last_check',
                       'failures','active_run','phase','worker','turn_seq')", [], |r| r.get(0))?;
    match n {
        0 => Ok(false),
        11 => Ok(true),
        _ => bail!("incomplete schedule rule columns in the ledger"),
    }
}

/// Until the CLI opens the ledger, count retained runs just as its migration
/// does, and each schedule reports, as it did before the setting.
fn rule_columns(db: &Connection) -> Result<String> {
    let rules = if has_rules(db)? {
        "continuous, max_runs, goal_check, run_count, stop_reason, last_check"
    } else {
        "0, NULL, NULL, (SELECT count(*) FROM tasks WHERE schedule = schedules.uid), NULL, NULL"
    };
    let report: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('schedules') WHERE name = 'report')", [], |r| r.get(0))?;
    Ok(format!("{rules}, {}", if report { "report" } else { "1" }))
}

fn map(r: &rusqlite::Row) -> rusqlite::Result<Schedule> {
    Ok(Schedule {
        id: r.get(0)?,
        uid: r.get(1)?,
        name: r.get(2)?,
        cron: r.get(3)?,
        command: r.get(4)?,
        timeout: r.get(5)?,
        gate: r.get(6)?,
        target: r.get(7)?,
        project: r.get(8)?,
        task_type: r.get(9)?,
        pane: r.get(10)?,
        owner: r.get(11)?,
        paused_at: r.get(12)?,
        created_at: r.get(13)?,
        next_at: r.get(14)?,
        skipped: r.get(15)?,
        last_skip_at: r.get(16)?,
        continuous: r.get(17)?,
        max_runs: r.get(18)?,
        goal_check: r.get(19)?,
        run_count: r.get(20)?,
        stop_reason: r.get(21)?,
        last_check: r.get(22)?,
        report: r.get(23)?,
    })
}

fn has_table(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'schedules'", [], |r| r.get::<_, i64>(0)).map(|n| n > 0)
}

/// The folder of the prompt files, in the Skiff agent's folder, beside `types/`.
pub const PROMPTS: &str = "schedules";

/// A schedule's prompt file: `schedules/<uid>.md` in the agent's folder `dir`.
/// The uid never changes, so a rename keeps the file. Skiff names the file.
/// The person writes it.
pub fn prompt_file(dir: &Path, uid: &str) -> Result<PathBuf> {
    if uid.is_empty() || uid.len() > 16 || !uid.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("{uid:?} is not a schedule uid");
    }
    Ok(dir.join(PROMPTS).join(format!("{uid}.md")))
}

/// What Edit writes when the file is missing: a `# <name>` line. A heading
/// line is not part of the prompt.
pub fn stub(name: &str) -> String {
    format!("# {name}
")
}

/// The prompt in `text`: the file's text without a first `# ` heading line.
/// `None`: empty, or the heading alone.
pub fn prompt_of(text: &str) -> Option<String> {
    let t = text.trim_start();
    let body = match t.strip_prefix("# ") {
        Some(rest) => rest.split_once('\n').map(|(_, b)| b).unwrap_or_default(),
        None => t,
    };
    let body = body.trim();
    (!body.is_empty()).then(|| body.to_string())
}

/// The prompt of schedule `uid`, read from its file now. `None`: no file, or
/// no prompt in it.
pub fn prompt(dir: &Path, uid: &str) -> Option<String> {
    let bytes = std::fs::read(prompt_file(dir, uid).ok()?).ok()?;
    prompt_of(&String::from_utf8_lossy(&bytes))
}

/// The prompt's size in bytes, for the page. `None`: no prompt.
pub fn prompt_size(dir: &Path, uid: &str) -> Option<u64> {
    prompt(dir, uid).map(|p| p.len() as u64)
}

/// Makes the file with its stub when it is missing, for Edit. Keeps a file
/// that is there. Returns the file.
pub fn edit_prompt_file(dir: &Path, uid: &str, name: &str) -> Result<PathBuf> {
    let f = prompt_file(dir, uid)?;
    skiff_core::tasks::edit_stub_file(&dir.join(PROMPTS), f, &stub(name))
}

/// Writes `text` as the prompt of schedule `uid`, under its `# <name>` line.
/// Empty text leaves the stub alone: no prompt.
pub fn write_prompt(dir: &Path, uid: &str, name: &str, text: &str) -> Result<PathBuf> {
    let f = prompt_file(dir, uid)?;
    let body = text.trim();
    let all = if body.is_empty() { stub(name) } else { format!("{}\n{body}\n", stub(name)) };
    skiff_core::private_file::write(&f, all).with_context(|| format!("write {}", f.display()))?;
    Ok(f)
}

/// Every schedule, by name. A ledger from before schedules has none.
pub fn list(db: &Connection) -> Result<Vec<Schedule>> {
    if !has_table(db)? {
        return Ok(Vec::new());
    }
    let mut st = db.prepare(&format!("SELECT {COLUMNS}, {} FROM schedules ORDER BY name", rule_columns(db)?))?;
    let out = st.query_map([], map)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(out)
}

/// The schedule named `name`, or with the uid `name`.
pub fn get(db: &Connection, name: &str) -> Result<Option<Schedule>> {
    if !has_table(db)? {
        return Ok(None);
    }
    Ok(db.query_row(&format!("SELECT {COLUMNS}, {} FROM schedules WHERE name = ?1 OR uid = ?1", rule_columns(db)?), [name], map).optional()?)
}

/// schedules@2 covers ordinary cron edits. Only the CLI that receives the
/// write can confirm rule support. Its help exits before opening the ledger.
pub fn check_cli(cli: &Path, args: &[String]) -> Result<()> {
    let Some(action) = args.first() else { return Ok(()) };
    let flags = ["--continuous", "--max-runs", "--goal-check"];
    let key = |a: &String| a.split_once('=').map_or(a.as_str(), |(key, _)| key).to_owned();
    let changes_rules = args.iter().any(|a| flags.contains(&key(a).as_str()));
    let report = args.iter().any(|a| key(a) == "--report");
    if !changes_rules && !report {
        if !matches!(action.as_str(), "edit" | "resume" | "run-now") {
            return Ok(());
        }
        // An ordinary rename or manual start can also affect a bounded schedule.
        let name = args.get(1).context("missing schedule name")?;
        let db = crate::ledger::open_read(&crate::ledger::path()?)?;
        let s = get(&db, name)?.with_context(|| format!("no schedule named {name}"))?;
        if !s.continuous && !s.bounded() {
            return Ok(());
        }
    }
    let out = std::process::Command::new(cli)
        .args(["schedule", "edit", "--help"])
        .env_remove("SKIFF_SESSION")
        .output().context("cannot check skiff schedule options")?;
    if !out.status.success() {
        bail!("cannot check skiff schedule options ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
    }
    let help = String::from_utf8(out.stdout)?;
    let has = |flag: &str| help.split_whitespace().any(|word| word == flag);
    if !flags.iter().all(|flag| has(flag)) {
        bail!("Update the skiff CLI on this Host to use run limits, goal checks or continuous runs.");
    }
    if report && !has("--report") {
        bail!("Update the skiff CLI on this Host to change who hears of each run.");
    }
    Ok(())
}

/// The runs of schedule `uid`, newest first, at most `limit`, each with the
/// rows under it.
pub fn runs(db: &Connection, uid: &str, limit: i64) -> Result<Vec<(Row, Vec<Row>)>> {
    let has: i64 = db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name = 'schedule'", [], |r| r.get(0))?;
    if has == 0 {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = {
        let mut st = db.prepare("SELECT id FROM tasks WHERE schedule = ?1 ORDER BY id DESC LIMIT ?2")?;
        let out = st.query_map(rusqlite::params![uid, limit], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        out
    };
    let Some(oldest) = ids.last() else { return Ok(Vec::new()) };
    // A Skipper can put a plan and further tasks under its hand-off.
    let all = rows_with(db, "WHERE uid IN (
        WITH RECURSIVE tree(uid) AS (
            SELECT uid FROM tasks WHERE id >= ?1 AND schedule = ?2
            UNION SELECT t.uid FROM tasks t JOIN tree ON t.parent = tree.uid
        ) SELECT uid FROM tree)", &[oldest, &uid])?;
    let heads = crate::ledger::heads(&all);
    let (runs, children): (Vec<_>, Vec<_>) = all.into_iter().partition(|r| r.schedule.as_deref() == Some(uid));
    let mut out: Vec<_> = runs.into_iter().map(|run| (run, Vec::new())).collect();
    for child in children {
        if let Some((_, kids)) = out.iter_mut().find(|(run, _)| run.uid == heads[&child.uid]) {
            kids.push(child);
        }
    }
    out.reverse();
    Ok(out)
}

/// What came of a run, for the dot and the Last column.
pub const PENDING: &str = "pending";
pub const RUNNING: &str = "running";
pub const SKIPPED: &str = "skipped";

impl Schedule {
    pub fn bounded(&self) -> bool {
        self.max_runs.is_some() || self.goal_check.is_some()
    }
}

/// A direct prompt can finish with a recorded turn. A Skipper must also
/// finish the hand-off and the work under it.
fn step_status(k: &Row, all: Option<&[SessionInfo]>, strict: bool, before: Option<i64>) -> &'static str {
    use crate::ledger::SUCCEEDED;
    if k.is_plan() {
        return SUCCEEDED;
    }
    if matches!(k.state.as_str(), "pending" | "blocked") {
        return RUNNING;
    }
    if strict && k.pane_id.is_some() && all.is_none() {
        return RUNNING;
    }
    let pane = k.pane_id.as_deref().and_then(|p| session_of(all?, p));
    if pane.is_some_and(|s| s.turn.open || matches!(s.state, SessionState::Working | SessionState::Waiting)) {
        return RUNNING;
    }
    if k.state == "done" {
        return if k.ended_badly() { FAILED } else { SUCCEEDED };
    }
    if all.is_none() {
        return RUNNING;
    }
    let Some(s) = pane else { return FAILED };
    if k.interrupted_in(Some(s)) || s.agent_exit.is_some() || s.state == SessionState::Done {
        return FAILED;
    }
    if k.is_handoff() {
        return RUNNING;
    }
    if strict {
        if before.is_none_or(|seq| s.turn.seq <= seq as u64) {
            return RUNNING;
        }
        match s.turn.end.as_deref() {
            Some("done" | "quiet") => {}
            Some("error" | "stopped") => return FAILED,
            _ => return RUNNING,
        }
    }
    SUCCEEDED
}

pub fn run_status(run: &Row, kids: &[Row], all: Option<&[SessionInfo]>) -> &'static str {
    run_status_with_turn(run, kids, all, true, None)
}

/// Bounded schedules require the direct pane to finish a turn after
/// dispatch. Nested tasks and hand-offs need a ledger result.
pub fn run_status_with_turn(run: &Row, kids: &[Row], all: Option<&[SessionInfo]>, strict: bool, before: Option<i64>) -> &'static str {
    if run.state == "pending" {
        return PENDING;
    }
    if run.state != "done" {
        return RUNNING;
    }
    let mut failed = run.ended_badly();
    for k in kids {
        let seq = before.filter(|_| k.parent.as_ref() == Some(&run.uid));
        match step_status(k, all, strict, seq) {
            RUNNING => return RUNNING,
            FAILED => failed = true,
            _ => {}
        }
    }
    if failed { FAILED } else { crate::ledger::SUCCEEDED }
}

/// When a schedule runs, in words. A continuous schedule has no time: a
/// cron line it still has does not show.
pub fn when_text(continuous: bool, cron: &str) -> String {
    if continuous {
        "Continuous".into()
    } else {
        When::from_cron(cron).words()
    }
}

/// A run is open while it is pending or running: the next one is skipped.
pub fn is_open(status: &str) -> bool {
    matches!(status, PENDING | RUNNING)
}

/// A schedule as `skiff schedule ls --json` and the app show it.
#[derive(Clone, Serialize)]
pub struct Summary {
    #[serde(flatten)]
    pub schedule: Schedule,
    /// The When sentence in words.
    pub when: String,
    /// No sentence shows the cron: the app shows it after the words.
    pub custom: bool,
    /// The next run in local time, `Nov 11 01:30`. `None` while paused.
    pub next: Option<String>,
    /// What came of the last run, or `skipped` when the last due time was
    /// skipped. `None`: no run yet.
    pub last: Option<&'static str>,
    /// A run is open: Run now is off.
    pub open: bool,
    /// The prompt file, relative to the agent's folder: `schedules/<uid>.md`.
    pub prompt_file: String,
    /// The prompt's size in bytes. `None`: no prompt.
    pub prompt: Option<u64>,
    /// The newest runs, newest first, each with its child rows.
    pub runs: Vec<RunView>,
}

#[derive(Clone, Serialize)]
pub struct RunView {
    #[serde(flatten)]
    pub row: Row,
    /// `pending`, `running`, `failed` or `succeeded`.
    pub status: &'static str,
    /// The run's start in local time.
    pub at: String,
    pub kids: Vec<Row>,
}

/// The local time of a ledger timestamp.
pub fn local_of(utc: &str) -> String {
    cron::parse_utc(utc).map(cron::short_time).unwrap_or_default()
}

/// Every schedule with its words, next run, last outcome and its newest
/// `keep` runs. `all`: the Host's sessions, for running agent steps.
/// `dir`: the agent's folder, for the prompt files.
pub fn summaries(db: &Connection, dir: &Path, all: Option<&[SessionInfo]>, keep: i64) -> Result<Vec<Summary>> {
    list(db)?.into_iter().map(|s| summary(db, dir, s, all, keep)).collect()
}

pub fn summary(db: &Connection, dir: &Path, s: Schedule, all: Option<&[SessionInfo]>, keep: i64) -> Result<Summary> {
    let w = When::from_cron(&s.cron);
    let rules = has_rules(db)?;
    let (active, before, verifying): (Option<String>, Option<i64>, bool) = if rules {
        db.query_row(
            "SELECT active_run, turn_seq, coalesce(phase IN ('verify','checking'),0) FROM schedules WHERE uid=?1", [&s.uid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
    } else {
        (None, None, false)
    };
    let runs: Vec<RunView> = runs(db, &s.uid, keep.max(1))?
        .into_iter()
        .map(|(row, kids)| {
            let status = if !rules || active.as_ref() == Some(&row.uid) {
                if verifying || (s.goal_check.is_some() && row.state == "done") {
                    RUNNING
                } else {
                    run_status_with_turn(&row, &kids, all, s.bounded(), before)
                }
            } else if row.ended_badly() || (row.outcome.is_none() && kids.iter().any(Row::ended_badly)) {
                FAILED
            } else {
                crate::ledger::SUCCEEDED
            };
            RunView { status, at: local_of(&row.sent_at), row, kids }
        })
        .collect();
    let newest = runs.first();
    let open = newest.is_some_and(|r| is_open(r.status));
    let skipped_last = match (&s.last_skip_at, newest) {
        (Some(skip), Some(r)) => skip.as_str() > r.row.sent_at.as_str(),
        (Some(_), None) => true,
        _ => false,
    };
    let last = if skipped_last && !open { Some(SKIPPED) } else { newest.map(|r| r.status) };
    let next = if s.paused_at.is_some() { None } else { s.next_at.as_deref().map(local_of) };
    let runs = if keep == 0 { Vec::new() } else { runs };
    let prompt_file = format!("{PROMPTS}/{}.md", s.uid);
    let prompt = prompt_size(dir, &s.uid);
    Ok(Summary { when: when_text(s.continuous, &s.cron), custom: !s.continuous && w.is_custom(), next, last, open, runs, prompt_file, prompt, schedule: s })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heading line is the file's name for the person; the prompt is the rest.
    #[test]
    fn the_prompt_is_the_file_without_its_heading() {
        assert_eq!(prompt_of("# nightly\n"), None);
        assert_eq!(prompt_of("# nightly\n\nFix the tests.\n"), Some("Fix the tests.".into()));
        assert_eq!(prompt_of("Fix the tests."), Some("Fix the tests.".into()));
        assert_eq!(prompt_of("  \n"), None);
        assert!(prompt_file(Path::new("/a"), "../x").is_err());
    }

    /// A continuous schedule says so, whatever cron line it has.
    #[test]
    fn a_continuous_schedule_shows_no_time() {
        assert_eq!(when_text(true, "*/30 * * * *"), "Continuous");
        assert_eq!(when_text(true, ""), "Continuous");
        assert_eq!(when_text(false, "*/30 * * * *"), When::from_cron("*/30 * * * *").words());
    }
}

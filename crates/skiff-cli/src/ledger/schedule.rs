//! `skiff schedule` (#262): the schedules in the ledger, and their runs.
//! skiffd runs `skiff schedule tick` each half minute. A due schedule gets a
//! run row, an ordinary task row with `tasks.schedule` set, and a detached
//! `skiff schedule fire` runs it: the command with its time limit, the gate,
//! then the agent step as a child row of the run.

mod display;
mod execution;

use execution::{advance, complete, phase, stop, Action};

use display::{ls, show, target_words};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use skiff_client::ledger::{auto_close, gen, path, rows, Row, FAILED, GRAND, SUCCEEDED};
use skiff_client::schedule::{
    self as sched,
    cron::{self, Cron},
    when::{self, Words},
    Schedule,
};
use skiff_core::session::SessionInfo;

use super::paths::new_uid;
use super::read::{full_list, one, project_of};
use super::schema::{open, open_at, NOW};
use super::write::{check_send, check_writer, insert_in, message, read_stdin, scope, send_row, settle_last_send, New, Scope, SendOpts, SAME_SEND};
use skiff_client::skipper;
use crate::clock::clock;
use crate::{resolve, ScheduleCmd, ScheduleGate, ScheduleSpec, ScheduleTarget};

/// A due time older than this when skiffd sees it was missed: the computer
/// slept, or skiffd was not running. It is not caught up.
const LATE: i64 = 120;
/// The agent gets the end of the command's output, this many bytes.
const TAIL: usize = 16 * 1024;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

pub async fn run(socket: &Path, cmd: ScheduleCmd, person: bool) -> Result<i32> {
    match cmd {
        ScheduleCmd::Tick => return tick(socket).await.map(|_| 0),
        ScheduleCmd::Fire { run } => return fire(socket, &run).await.map(|_| 0),
        ScheduleCmd::Ls { json } => return ls(socket, json).await.map(|_| 0),
        ScheduleCmd::Show { name, json } => return show(socket, &name, json).await.map(|_| 0),
        _ => {}
    }
    let file = path()?;
    let mut db = open()?;
    check_writer(socket, &db, person).await?;
    match cmd {
        ScheduleCmd::Add { name, spec } => {
            let mut d = Draft { name, report: true, ..Draft::default() };
            apply(&mut d, spec)?;
            check(&d)?;
            let tx = db.unchecked_transaction()?;
            if sched::get(&tx, &d.name)?.is_some() {
                bail!("a schedule named {} exists. Use skiff schedule edit {}. Nothing changed", d.name, d.name);
            }
            let uid = new_uid(&tx)?;
            let next = d.next();
            tx.execute(
                &format!(
                    "INSERT INTO schedules (uid, name, cron, command, timeout, gate, target, project, type, pane, owner, created_at, next_at, continuous, max_runs, goal_check, report)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, {NOW}, ?12, ?13, ?14, ?15, ?16)"
                ),
                params![uid, d.name, d.cron, d.command, d.timeout, d.gate, d.target, d.project, d.task_type, d.pane, d.owner, next, d.continuous, d.max_runs, d.goal_check, d.report],
            )?;
            // The prompt file first: a schedule never fires without the prompt it was given.
            let prompt = sched::write_prompt(&agent_dir(&file)?, &uid, &d.name, d.text.as_deref().unwrap_or_default())?;
            tx.commit()?;
            println!("added schedule {} ({uid}): {}", d.name, sched::when_text(d.continuous, &d.cron));
            if let Some(n) = next.as_deref().map(|n| clock().stamp_utc(n)) {
                println!("next run {n}");
            }
            println!("prompt {}", prompt.display());
        }
        ScheduleCmd::Edit { name, rename, spec } => {
            let s = find(&db, &name)?;
            let mut d = Draft::of(&s);
            if let Some(n) = rename {
                d.name = n.trim().to_string();
            }
            apply(&mut d, spec)?;
            check(&d)?;
            let stage = phase(&db, &s)?;
            let all = if stage.as_deref() == Some("settle") { full_list(socket).await } else { None };
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if find(&tx, &name)? != s || phase(&tx, &s)? != stage {
                bail!("schedule {} changed during the edit. Nothing saved", s.name);
            }
            if d.name != s.name && sched::get(&tx, &d.name)?.is_some() {
                bail!("a schedule named {} exists. Nothing changed", d.name);
            }
            let next = if d.cron != s.cron || d.continuous != s.continuous || s.next_at.is_none() { d.next() } else { s.next_at.clone() };
            let changed = d.goal_check != s.goal_check || d.project != s.project;
            // A paused series gets no ticks. Settle completed work here
            // before editing so that it retains its original rules.
            if stage.as_deref() == Some("settle") && s.goal_check.is_none() {
                execution::settle(&tx, &s, all.as_deref(), true)?;
            }
            // A schedule has one open run at most, so an edit never meets a
            // second run. The open run keeps the rules it started with. A
            // goal check that the edit removes is not run for it.
            let open = phase(&tx, &s)?;
            if open.as_deref() == Some("verify") && d.goal_check.is_none() {
                tx.execute("UPDATE schedules SET phase = 'settle' WHERE id = ?1", [s.id])?;
            }
            tx.execute(
                "UPDATE schedules SET name = ?2, cron = ?3, command = ?4, timeout = ?5, gate = ?6, target = ?7, project = ?8, type = ?9, pane = ?10, owner = ?11, next_at = ?12,
                 continuous = ?13, max_runs = ?14, goal_check = ?15, last_check = CASE WHEN ?16 THEN NULL ELSE last_check END, report = ?17 WHERE id = ?1",
                params![s.id, d.name, d.cron, d.command, d.timeout, d.gate, d.target, d.project, d.task_type, d.pane, d.owner, next, d.continuous, d.max_runs, d.goal_check, changed, d.report],
            )?;
            // With a run open, the limit stops the schedule when that run ends.
            if open.is_none() && d.max_runs.is_some_and(|n| n <= s.run_count) {
                stop(&tx, &s, "limit")?;
            }
            // --text writes the file. Without it, the file stays as the person wrote it.
            // The file before the commit: a failed write changes neither.
            let prompt = d.text.as_deref().map(|t| sched::write_prompt(&agent_dir(&file)?, &s.uid, &d.name, t)).transpose()?;
            tx.commit()?;
            if let Some(f) = prompt {
                println!("prompt {}", f.display());
            }
            println!("changed schedule {}", d.name);
        }
        ScheduleCmd::Rm { name } => {
            let s = find(&db, &name)?;
            db.execute("DELETE FROM schedules WHERE id = ?1", [s.id])?;
            println!("deleted schedule {}. Its runs stay in the ledger", s.name);
            let f = sched::prompt_file(&agent_dir(&file)?, &s.uid)?;
            if f.exists() {
                println!("its prompt file stays: {}", f.display());
            }
        }
        ScheduleCmd::Pause { name } => {
            let s = find(&db, &name)?;
            db.execute(&format!("UPDATE schedules SET paused_at = coalesce(paused_at, {NOW}) WHERE id = ?1"), [s.id])?;
            println!("paused schedule {}", s.name);
        }
        ScheduleCmd::Resume { name } => {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let s = find(&tx, &name)?;
            if s.max_runs.is_some_and(|n| n <= s.run_count) && phase(&tx, &s)?.is_none() {
                bail!("schedule {} reached its run limit. Raise or clear --max-runs first", s.name);
            }
            tx.execute("UPDATE schedules SET paused_at = NULL, next_at = ?2, failures = CASE WHEN stop_reason IS NULL THEN failures ELSE 0 END, stop_reason = NULL WHERE id = ?1", params![s.id, Draft::of(&s).next()])?;
            tx.commit()?;
            println!("resumed schedule {}", s.name);
        }
        ScheduleCmd::RunNow { name } => {
            let snapshot = find(&db, &name)?;
            let stage = phase(&db, &snapshot)?;
            let all = full_list(socket).await;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let s = find(&tx, &name)?;
            if s != snapshot || stage != phase(&tx, &s)? || s.paused_at.is_some() || s.stop_reason.is_some() {
                bail!("schedule {} changed, paused or stopped. Nothing started", s.name);
            }
            let action = advance(&tx, &file, &s, all.as_deref(), true)?;
            let Action::Start(run) = action else {
                tx.commit()?;
                if let Action::Dispatch(uid) = action {
                    launch(&mut db, socket, &uid)?;
                }
                bail!("schedule {} is busy, waiting or stopped. Nothing started", s.name);
            };
            tx.commit()?;
            launch(&mut db, socket, &run)?;
            println!("started run {run} of schedule {}", s.name);
        }
        ScheduleCmd::Tick | ScheduleCmd::Fire { .. } | ScheduleCmd::Ls { .. } | ScheduleCmd::Show { .. } => unreachable!(),
    }
    Ok(0)
}

fn find(db: &Connection, name: &str) -> Result<Schedule> {
    sched::get(db, name)?.with_context(|| format!("no schedule named {name}. skiff schedule ls lists them"))
}

/// The Skiff agent's folder: the ledger's, where `schedules/` holds the prompts.
fn agent_dir(file: &Path) -> Result<PathBuf> {
    file.parent().map(Path::to_path_buf).context("the ledger has no folder")
}

fn next_of(cron: &str) -> Option<String> {
    Cron::parse(cron).ok().and_then(|c| c.next_after(now())).map(cron::utc)
}

/// A schedule's fields, while `add` or `edit` sets them.
#[derive(Default)]
struct Draft {
    name: String,
    cron: String,
    continuous: bool,
    report: bool,
    max_runs: Option<i64>,
    goal_check: Option<String>,
    command: Option<String>,
    timeout: Option<i64>,
    gate: Option<String>,
    target: Option<String>,
    project: Option<String>,
    task_type: Option<String>,
    pane: Option<String>,
    owner: Option<String>,
    /// The prompt `--text` gave, for the file. `None`: not given.
    text: Option<String>,
}

impl Draft {
    fn next(&self) -> Option<String> {
        if self.continuous { None } else { next_of(&self.cron) }
    }

    fn of(s: &Schedule) -> Draft {
        Draft {
            name: s.name.clone(),
            cron: s.cron.clone(),
            continuous: s.continuous,
            report: s.report,
            max_runs: s.max_runs,
            goal_check: s.goal_check.clone(),
            command: s.command.clone(),
            timeout: s.timeout,
            gate: s.gate.clone(),
            target: s.target.clone(),
            project: s.project.clone(),
            task_type: s.task_type.clone(),
            pane: s.pane.clone(),
            owner: s.owner.clone(),
            text: None,
        }
    }
}

/// Empty text clears a field.
fn some(v: String) -> Option<String> {
    let t = v.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn apply(d: &mut Draft, spec: ScheduleSpec) -> Result<()> {
    // The fields given with a value: one the target does not use is refused
    // below. Empty text clears a field, and is never refused.
    let given = |v: &Option<String>| v.as_deref().is_some_and(|v| !v.trim().is_empty());
    let (gave_type, gave_pane, gave_skipper, gave_gate) = (given(&spec.task_type), given(&spec.pane), given(&spec.skipper), spec.gate.is_some());
    let words = Words { every: spec.every, at: spec.at, on: spec.on, day: spec.day, between: spec.between };
    match spec.cron {
        Some(_) if !words.is_empty() => bail!("--cron does not go with --every, --at, --on, --day or --between. Nothing changed"),
        Some(c) => d.cron = c.split_whitespace().collect::<Vec<_>>().join(" "),
        None if !words.is_empty() => d.cron = when::from_words(&words).map_err(anyhow::Error::msg)?.cron(),
        None => {}
    }
    if let Some(v) = spec.continuous {
        d.continuous = v;
    }
    // A continuous schedule has no time: it keeps no cron line.
    if d.continuous {
        d.cron.clear();
    } else if d.cron.is_empty() {
        bail!("give the time with --every and its words, or with --cron. Nothing changed");
    }
    if let Some(v) = spec.report {
        d.report = v;
    }
    if let Some(n) = spec.max_runs {
        if n < 0 {
            bail!("--max-runs must be zero or greater");
        }
        d.max_runs = (n > 0).then_some(n);
    }
    if let Some(command) = spec.goal_check {
        d.goal_check = some(command);
    }
    if let Some(c) = spec.command {
        d.command = some(c);
    }
    if let Some(t) = spec.timeout {
        if t <= 0 {
            bail!("--timeout is a number of seconds above 0. Nothing changed");
        }
        d.timeout = Some(t);
    }
    if let Some(g) = spec.gate {
        d.gate = Some(match g {
            ScheduleGate::Always => "always",
            ScheduleGate::OnFail => "on-fail",
            ScheduleGate::OnOutput => "on-output",
        }
        .to_string());
    }
    if let Some(t) = spec.to {
        d.target = match t {
            ScheduleTarget::Type => Some("type".into()),
            ScheduleTarget::Pane => Some("pane".into()),
            ScheduleTarget::Skipper => Some("skipper".into()),
            ScheduleTarget::None => None,
        };
    }
    if let Some(t) = spec.task_type {
        d.task_type = some(t);
    }
    if let Some(p) = spec.project {
        d.project = some(p);
    }
    if let Some(p) = spec.pane {
        d.pane = some(p);
    }
    if let Some(o) = spec.skipper {
        d.owner = some(o).map(|o| owner(&o)).transpose()?;
    }
    if let Some(t) = spec.text {
        // Empty text clears the prompt: the file keeps its heading line only.
        d.text = Some(if t == "-" { read_stdin()? } else { t });
    }
    // Only what the target uses stays. A field given now that the target
    // does not use is refused; one kept from before is cleared.
    let target = d.target.clone();
    let to = target.as_deref().unwrap_or("none");
    let unused = [
        (gave_type && to != "type", "--type is for --to type"),
        (gave_pane && to != "pane", "--pane is for --to pane"),
        (gave_skipper && to != "skipper", "--skipper is for --to skipper"),
    ];
    if let Some((_, why)) = unused.iter().find(|(bad, _)| *bad) {
        bail!("{why}, and this schedule goes to {to}. Nothing changed");
    }
    if gave_gate && (d.command.is_none() || target.is_none()) {
        bail!("--gate decides when a command's output goes on, so it needs --command and a --to other than none. Nothing changed");
    }
    if target.as_deref() != Some("type") {
        d.task_type = None;
    }
    if target.as_deref() != Some("pane") {
        d.pane = None;
    }
    match target.as_deref() {
        Some("skipper") => d.owner = Some(d.owner.take().unwrap_or_else(|| GRAND.into())),
        _ => d.owner = None,
    }
    if d.command.is_none() || target.is_none() {
        d.gate = None;
    }
    Ok(())
}

/// The owner key of `--skipper`: `grand` for Admiral, a project's name, or
/// `fleet:<fleet>`. A bare name that is a project and a fleet is refused, as
/// `skiff ledger handoff` refuses it.
fn owner(arg: &str) -> Result<String> {
    if arg.eq_ignore_ascii_case(GRAND) || arg.eq_ignore_ascii_case(skiff_core::config::ADMIRAL) {
        return Ok(GRAND.into());
    }
    let cfg = skiff_core::config::load()?;
    Ok(match scope(&cfg, arg)? {
        Scope::Project(p) => p,
        Scope::Fleet(f) => skipper::fleet_scope(&f),
    })
}

/// A name: letters, digits, `.`, `_` and `-`, starting with a letter or a digit.
fn check_name(name: &str) -> Result<()> {
    let ok = name.len() <= 60
        && name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !ok {
        bail!("a schedule name is letters, digits, ., _ and -, as in nightly-tests, not {name:?}. Nothing changed");
    }
    Ok(())
}

fn check(d: &Draft) -> Result<()> {
    check_name(&d.name)?;
    if d.continuous && d.max_runs.is_none() && d.goal_check.is_none() {
        bail!("--continuous true needs --max-runs or --goal-check");
    }
    if d.goal_check.is_some() && d.project.is_none() {
        bail!("--goal-check needs --project");
    }
    if (d.max_runs.is_some() || d.goal_check.is_some()) && d.command.is_none() && d.target.is_none() {
        bail!("a schedule with a limit or goal needs --command or --to");
    }
    if !d.continuous {
        if let Err(e) = Cron::parse(&d.cron) {
            bail!("{e} Nothing changed");
        }
    }
    let cfg = skiff_core::config::load()?;
    let project = |p: &str| -> Result<()> {
        if cfg.projects.iter().any(|x| x.name == p) {
            Ok(())
        } else {
            bail!("no project {p:?} in {}. Nothing changed", skiff_core::config::config_path().display())
        }
    };
    if let Some(p) = &d.project {
        project(p)?;
    }
    match d.target.as_deref() {
        Some("type") => {
            let t = d.task_type.as_deref().context("--to type needs --type. Nothing changed")?;
            skiff_core::tasks::check_name(t)?;
            if d.project.is_none() {
                bail!("--to type needs --project: the new session starts in its folder. Nothing changed");
            }
        }
        Some("pane") if d.pane.is_none() => bail!("--to pane needs --pane NAME. Nothing changed"),
        Some("skipper") => match d.owner.as_deref().map(|o| (o, skipper::scope_fleet(o))) {
            Some((_, Some(f))) if !skipper::is_fleet(&cfg, f) => {
                bail!("no fleet {f:?} in {}. Nothing changed", skiff_core::config::config_path().display())
            }
            Some((o, None)) if o != GRAND => project(o)?,
            _ => {}
        },
        _ => {}
    }
    Ok(())
}

/// The run row's text.
fn run_text(s: &Schedule) -> String {
    let mut parts = Vec::new();
    if let Some(c) = &s.command {
        parts.push(format!("run `{c}`"));
    }
    if s.target.is_some() {
        let gate = match s.gate.as_deref() {
            Some("on-fail") => "if it fails, ",
            Some("on-output") => "if it prints anything, ",
            _ => "",
        };
        parts.push(format!("{gate}send the prompt to {}", target_words(s)));
    }
    if parts.is_empty() {
        parts.push("nothing to run".into());
    }
    format!("Schedule {}: {}.", s.name, parts.join(", then "))
}

/// Adds the run row of `s` in the caller's transaction `tx`: sent, no pane,
/// the schedule's uid. Returns its uid.
fn start_run(tx: &Transaction, file: &Path, s: &Schedule) -> Result<String> {
    let n = New {
        plan: false,
        parent: None,
        pane_id: None,
        pane_gen: None,
        project: s.project.clone().unwrap_or_default(),
        task: run_text(s),
        title: Some(s.name.clone()),
        state: "sent".into(),
        result: None,
        reference: None,
        task_type: s.task_type.clone(),
        socket: None,
        owner: GRAND.into(),
        handoff: false,
        expects: None,
    };
    let (_, uid, _, _) = insert_in(tx, file, n)?;
    tx.execute("UPDATE tasks SET schedule = ?2 WHERE uid = ?1", params![uid, s.uid])?;
    if tx.execute("UPDATE schedules SET run_count = run_count + 1, active_run = ?2, phase = 'ready', turn_seq = NULL
        WHERE id = ?1 AND paused_at IS NULL AND stop_reason IS NULL AND active_run IS NULL
        AND (max_runs IS NULL OR run_count < max_runs)", params![s.id, uid])? != 1 {
        bail!("schedule {} cannot start", s.name);
    }
    Ok(uid)
}

/// Starts the run `run`. A run that cannot start ends failed, so it does
/// not hold the schedule open.
fn launch(db: &mut Connection, socket: &Path, run: &str) -> Result<()> {
    let Err(e) = spawn_fire(socket, run) else { return Ok(()) };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another caller may already have claimed this launch.
    if tx.execute(&format!("UPDATE schedules SET paused_at={NOW}, stop_reason='error',
        last_check=CASE WHEN phase='verify' THEN ?2 ELSE last_check END, active_run=NULL, phase=NULL,
        next_at=NULL WHERE active_run=?1 AND phase IN ('ready','verify')"), params![run, short(&e)])? == 1 {
        tx.execute(&format!("UPDATE tasks SET state='done',outcome='failed',reported_at={NOW},updated_at={NOW},ref=?2 WHERE uid=?1 AND state='sent'"), params![run, short(&e)])?;
    }
    tx.commit()?;
    Err(e)
}

/// Starts `skiff schedule fire RUN` in its own session, apart from the
/// caller: a command may run for minutes.
fn spawn_fire(socket: &Path, run: &str) -> Result<()> {
    let exe = std::env::current_exe().context("find this skiff binary")?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--socket")
        .arg(socket)
        .args(["schedule", "fire", run])
        .env_remove("SKIFF_SESSION")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().context("start skiff schedule fire")?;
    Ok(())
}

/// One scheduler step: each due schedule starts a run, or skips it while a
/// run is open, and each pending agent step is sent again. No ledger yet:
/// nothing to do, and no file is made.
async fn tick(socket: &Path) -> Result<()> {
    let file = path()?;
    if !file.exists() {
        return Ok(());
    }
    let mut db = open_at(&file)?;
    let list = sched::list(&db)?.into_iter().map(|s| {
        let stage = phase(&db, &s)?;
        Ok((s, stage))
    }).collect::<Result<Vec<_>>>()?;
    if list.is_empty() {
        return Ok(());
    }
    let all = full_list(socket).await;
    for (snapshot, stage) in list {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(s) = sched::get(&tx, &snapshot.uid)? else { continue };
        if s != snapshot || stage != phase(&tx, &s)? || s.paused_at.is_some() || s.stop_reason.is_some() {
            continue;
        }
        let action = match advance(&tx, &file, &s, all.as_deref(), false) {
            Ok(action) => action,
            Err(e) => {
                eprintln!("skiff: schedule {}: {e:#}", s.name);
                continue;
            }
        };
        tx.commit()?;
        match action {
            Action::Start(run) | Action::Dispatch(run) => {
                if let Err(e) = launch(&mut db, socket, &run) {
                    eprintln!("skiff: run {run} of schedule {} did not start: {e:#}", s.name);
                }
            }
            Action::Retry(uid) => {
                let run = one(&db, &uid)?;
                let kids = rows(&db, "WHERE parent = ?1 AND state = 'pending'", Some(&uid))?;
                let step = match kids.first() {
                    Some(k) => deliver(socket, &db, k, None).await,
                    None => Ok(Step::Sent),
                };
                after_send(&mut db, &run, step)?;
            }
            Action::Hold => {}
        }
    }
    Ok(())
}

/// What the agent step's send came to.
enum Step {
    Sent,
    /// The session was busy or waiting: the run stays pending.
    Pending,
}

/// Retry an edited step on the next tick, under its current pane lock.
async fn deliver(socket: &Path, db: &Connection, row: &Row, text: Option<String>) -> Result<Step> {
    let lock = row.pane_id.as_deref().context("the schedule step has no pane")
        .and_then(|pane| super::write::pane_lock(&path()?, pane));
    let _lock = match lock {
        Ok(lock) => lock,
        Err(e) => return step_outcome(db, row, Err(e)),
    };
    if let Err(e) = check_send(db, row) {
        return step_outcome(db, row, Err(e));
    }
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM schedules WHERE active_run=?1 AND paused_at IS NULL AND stop_reason IS NULL)",
        [&row.parent], |r| r.get::<_, bool>(0))? {
        return Ok(Step::Pending);
    }
    // A previous attempt may have reached the pane before the row changed.
    match settle_last_send(db, row) {
        Ok(true) => return Ok(Step::Sent),
        Err(e) => {
            eprintln!("skiff: schedule step {}: {e:#}", row.uid);
            return Ok(Step::Pending);
        }
        Ok(false) => {}
    }
    let sent = send_row(socket, db, row, SendOpts { text: text.into_iter().collect(), enter: true, shell: false, expect: None }).await;
    step_outcome(db, row, sent)
}

fn step_outcome(db: &Connection, row: &Row, sent: Result<i32>) -> Result<Step> {
    let e = match sent {
        Ok(0 | 8 | 11) => return Ok(Step::Sent),
        Ok(3 | 4 | 9) => return Ok(Step::Pending),
        Ok(c) => anyhow::anyhow!("the send was refused (exit {c})"),
        Err(e) if super::refusal_reason(&e) == Some("changed") => return Ok(Step::Pending),
        Err(e) if super::conflict_delivery(super::refusal_reason(&e)).is_some() => return Ok(Step::Sent),
        Err(e) => e,
    };
    let closed = db.execute(
        &format!("UPDATE tasks SET state = 'done', outcome = ?7, reported_at = {NOW}, updated_at = {NOW} WHERE {SAME_SEND} AND state = 'pending'"),
        params![row.id, row.uid, row.state, row.pane_id, row.pane_gen, row.task, FAILED],
    )?;
    if closed == 0 {
        return Ok(Step::Pending);
    }
    Err(e)
}

/// The error as one short line, for the run's `ref`.
fn short(e: &anyhow::Error) -> String {
    let s = format!("{e:#}");
    let line = s.lines().next().unwrap_or_default();
    if line.chars().count() <= 120 {
        return line.to_owned();
    }
    // Cut at a word, not in one.
    let cut: String = line.chars().take(119).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}…", cut.trim_end_matches([',', '.', ':', ';']))
}

/// Succeeded unless the command failed: the run's `ref` says how it ended.
fn command_outcome(run: &Row) -> &'static str {
    match run.reference.as_deref() {
        None | Some("exit 0") => SUCCEEDED,
        Some(_) => FAILED,
    }
}

/// Ends the run: done, with its outcome, reported (the scheduler tells no
/// one), and closed once nothing under it is open.
fn finish(db: &mut Connection, run: &Row, outcome: &str, reference: Option<&str>) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let agent: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE parent=?1)", [&run.uid], |r| r.get(0))?;
    // Dispatch does not establish an outcome. A failed command remains a
    // failure even while its follow-up work holds the schedule open.
    let outcome = (!agent || outcome == FAILED).then_some(outcome);
    tx.execute(
        &format!("UPDATE tasks SET state = 'done', outcome = ?2, ref = coalesce(?3, ref), reported_at = {NOW}, updated_at = {NOW} WHERE id = ?1"),
        params![run.id, outcome, reference],
    )?;
    tx.execute("UPDATE schedules SET phase = 'settle', worker = NULL WHERE active_run = ?1", [&run.uid])?;
    if !agent {
        if let Some(s) = sched::get(&tx, run.schedule.as_deref().context("missing schedule uid")?)? {
            if s.goal_check.is_some() {
                tx.execute("UPDATE schedules SET phase='verify' WHERE active_run=?1", [&run.uid])?;
            } else {
                complete(&tx, &s, &one(&tx, &run.uid)?, None)?;
            }
        }
    }
    tx.commit()?;
    auto_close(db)?;
    Ok(())
}

/// How the command ended.
struct Ran {
    /// `exit 0`, `exit 101`, `timed out after 600 s`, `did not start`.
    word: String,
    ok: bool,
    printed: bool,
    secs: u64,
    tail: Option<PathBuf>,
}

/// The project's folder, else the home folder.
fn folder(s: &Schedule) -> PathBuf {
    let cfg = skiff_core::config::load().ok();
    s.project
        .as_deref()
        .and_then(|p| cfg.as_ref()?.projects.iter().find(|x| x.name == p).map(|x| x.path.clone()))
        .filter(|p| p.is_dir())
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Runs the command in the project folder, with the login shell's
/// environment skiffd has, and its time limit. The whole output is the run's
/// result; its end goes in `tail.txt` for the agent.
async fn run_command(socket: &Path, s: &Schedule, command: &str, run: &Row, check: bool) -> Result<Ran> {
    let dir = PathBuf::from(run.work_dir.as_deref().context("the run has no work folder")?);
    let log_path = dir.join(if check { "check.log" } else { "output.log" });
    let log = std::fs::File::create(&log_path).with_context(|| format!("create {}", log_path.display()))?;
    let cwd = if check || (s.bounded() && s.project.is_some()) {
        let cfg = skiff_core::config::load()?;
        cfg.projects.iter().find(|p| Some(&p.name) == s.project.as_ref() && p.path.is_dir())
            .context("the schedule project folder is missing")?.path.clone()
    } else {
        folder(s)
    };
    let limit = s.timeout.unwrap_or(sched::TIMEOUT).max(1) as u64;
    let mut cmd = tokio::process::Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(command)
        .current_dir(&cwd)
        .env("SKIFF_SOCKET", socket)
        .env_remove("SKIFF_SESSION")
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .kill_on_drop(true);
    let start = Instant::now();
    let (word, ok) = match cmd.spawn() {
        Err(e) => (format!("did not start: {e}"), false),
        Ok(mut child) => match tokio::time::timeout(Duration::from_secs(limit), child.wait()).await {
            Ok(Ok(st)) => match st.code() {
                Some(c) => (format!("exit {c}"), c == 0),
                None => ("killed".to_string(), false),
            },
            Ok(Err(e)) => (format!("did not end: {e}"), false),
            Err(_) => {
                if let Some(pid) = child.id() {
                    // The whole group: a shell's children too.
                    unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
                }
                let _ = child.wait().await;
                (format!("timed out after {limit} s"), false)
            }
        },
    };
    let secs = start.elapsed().as_secs();
    if check {
        return Ok(Ran { word, ok, printed: false, secs, tail: None });
    }
    let output = std::fs::read(&log_path).unwrap_or_default();
    let text = String::from_utf8_lossy(&output);
    let printed = !text.trim().is_empty();
    let result = run.result_path.as_deref().map(PathBuf::from).unwrap_or_else(|| dir.join("result.md"));
    let body = format!("# {}\n\n`{command}` in {}: {word} after {secs} s.\n\n```text\n{}\n```\n", s.name, cwd.display(), text.trim_end());
    std::fs::write(&result, body).with_context(|| format!("write {}", result.display()))?;
    let tail = printed
        .then(|| {
            let from = output.len().saturating_sub(TAIL);
            let p = dir.join("tail.txt");
            std::fs::write(&p, &output[from..]).ok().map(|_| p)
        })
        .flatten();
    Ok(Ran { word, ok, printed, secs, tail })
}

/// Runs the run `uid`: the command, the gate, the agent step.
async fn fire(socket: &Path, uid: &str) -> Result<()> {
    let file = path()?;
    let mut db = open_at(&file)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let run = one(&tx, uid)?;
    // Only a schedule's run: any other row stays as it is.
    let Some(schedule) = run.schedule.as_deref() else {
        bail!("ledger row {} is not a schedule run. Nothing changed", run.uid);
    };
    let Some(s) = sched::get(&tx, schedule)?.filter(|s| s.uid == schedule) else {
        if run.state != "sent" {
            return Ok(());
        }
        drop(tx);
        return finish(&mut db, &run, FAILED, Some("the schedule is gone"));
    };
    let check = phase(&tx, &s)?.as_deref() == Some("verify");
    if (!check && run.state != "sent") || (check && run.state != "done") {
        return Ok(());
    }
    if tx.execute("UPDATE schedules SET phase = ?3, worker = ?4 WHERE id = ?1 AND active_run = ?2 AND phase = ?5 AND paused_at IS NULL AND stop_reason IS NULL",
        params![s.id, uid, if check { "checking" } else { "fire" }, std::process::id(), if check { "verify" } else { "ready" }])? != 1 {
        return Ok(());
    }
    tx.commit()?;
    if !check {
        work(socket, &mut db, &file, &s, &run).await?;
        // A command-only run can verify here, without an extra tick.
        if db.execute("UPDATE schedules SET phase='checking', worker=?2 WHERE active_run=?1
            AND phase='verify' AND paused_at IS NULL AND stop_reason IS NULL", params![uid, std::process::id()])? == 0 {
            return Ok(());
        }
    }
    let run = one(&db, uid)?;
    let command = s.goal_check.as_deref().context("missing goal check")?;
    let result = run_command(socket, &s, command, &run, true).await;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let word = result.map(|r| r.word).unwrap_or_else(|e| short(&e));
    complete(&tx, &s, &run, Some(&word))?;
    tx.commit()?;
    Ok(())
}

async fn work(socket: &Path, db: &mut Connection, file: &Path, s: &Schedule, run: &Row) -> Result<()> {
    if s.command.is_none() && s.target.is_none() {
        return finish(db, run, FAILED, Some("no command and no agent step"));
    }
    let mut note = String::new();
    let mut gate_open = true;
    if let Some(c) = s.command.clone() {
        let ran = match run_command(socket, s, &c, run, false).await {
            Ok(r) => r,
            Err(e) => return finish(db, run, FAILED, Some(&short(&e))),
        };
        db.execute(&format!("UPDATE tasks SET ref = ?2, updated_at = {NOW} WHERE id = ?1"), params![run.id, ran.word])?;
        gate_open = gate(s.gate.as_deref(), ran.ok, ran.printed);
        note = match &ran.tail {
            Some(t) => format!(" The command `{c}` ended: {} after {} s. The end of its output is in {}.", ran.word, ran.secs, t.display()),
            None => format!(" The command `{c}` ended: {} after {} s, with no output.", ran.word, ran.secs),
        };
    }
    let run = one(db, &run.uid)?;
    if s.target.is_none() || !gate_open {
        return finish(db, &run, command_outcome(&run), None);
    }
    let step = agent_step(socket, db, file, s, &run, &note).await;
    after_send(db, &run, step)
}

fn after_send(db: &mut Connection, run: &Row, step: Result<Step>) -> Result<()> {
    match step {
        Ok(Step::Sent) => finish(db, run, command_outcome(run), None),
        Ok(Step::Pending) => {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(&format!("UPDATE tasks SET state = 'pending', updated_at = {NOW} WHERE id = ?1"), [run.id])?;
            tx.execute("UPDATE schedules SET phase = 'pending', worker = NULL WHERE active_run = ?1", [&run.uid])?;
            tx.commit()?;
            Ok(())
        }
        Err(e) => finish(db, run, FAILED, Some(&short(&e))),
    }
}

/// The gate: the agent step runs always, only when the command failed
/// (`on-fail`), or only when it printed anything (`on-output`).
fn gate(gate: Option<&str>, ok: bool, printed: bool) -> bool {
    match gate {
        Some("on-fail") => !ok,
        Some("on-output") => printed,
        _ => true,
    }
}

/// The prompt on one line: a newline would press Enter in the agent's box.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The agent step's row under `run`, for the session `pane`.
/// `handoff`: the Skipper's owner key, for a hand-off.
fn add_step(db: &mut Connection, file: &Path, socket: &Path, s: &Schedule, run: &Row, pane: &SessionInfo, task: String, handoff: Option<&str>) -> Result<Row> {
    let project = match (handoff, &s.project) {
        (Some(o), _) => o.to_string(),
        (_, Some(p)) => p.clone(),
        _ => project_of(pane),
    };
    let n = New {
        plan: false,
        parent: Some(run.uid.clone()),
        pane_id: Some(pane.id.clone()),
        pane_gen: gen(pane),
        project,
        task,
        title: Some(s.name.clone()),
        state: "pending".into(),
        result: None,
        reference: None,
        task_type: s.task_type.clone(),
        socket: Some(socket.display().to_string()),
        owner: GRAND.into(),
        handoff: handoff.is_some(),
        expects: None,
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (_, uid, _, _) = insert_in(&tx, file, n)?;
    let step = one(&tx, &uid)?;
    tx.commit()?;
    Ok(step)
}

async fn agent_step(socket: &Path, db: &mut Connection, file: &Path, s: &Schedule, run: &Row, note: &str) -> Result<Step> {
    // Read now: an edit of the file takes effect at the next run.
    let text = sched::prompt(&agent_dir(file)?, &s.uid).unwrap_or_default();
    let prompt = one_line(&format!("{text}{note}"));
    if prompt.is_empty() {
        bail!("the agent step has no prompt");
    }
    let c = crate::connect(socket).await?;
    match (s.target.as_deref(), s.owner.as_deref()) {
        (Some("pane"), _) => {
            let name = s.pane.as_deref().unwrap_or_default();
            let all = c.list_sessions().await?;
            let pane = resolve::session(&all, name).map_err(|_| anyhow::anyhow!("the session {name} is gone"))?.clone();
            let step = add_step(db, file, socket, s, run, &pane, prompt, None)?;
            deliver(socket, db, &step, None).await
        }
        (Some("type"), _) => {
            let project = s.project.as_deref().context("the schedule has no project")?;
            let cfg = skiff_core::config::load()?;
            let dir = cfg.projects.iter().find(|p| p.name == project).map(|p| p.path.clone()).with_context(|| format!("the project {project} is gone"))?;
            let o = crate::sessions::New { name: Some(s.name.clone()), cwd: Some(dir), agent: None, task_type: s.task_type.clone(), model: None, role: None, command: Vec::new() };
            let spec = crate::sessions::spec(&c, o).await?;
            let info = c.create_session(spec).await?;
            let pane = crate::skipper::ready(&c, &info.id).await?;
            let step = add_step(db, file, socket, s, run, &pane, prompt, None)?;
            deliver(socket, db, &step, None).await
        }
        (Some("skipper"), None | Some(GRAND)) => {
            let found = skiff_client::skipper::open(&c, skiff_client::skipper::Open::Start).await?.context("skiffd did not start Admiral")?;
            let id = found.session.id.clone();
            if let Err(e) = super::claim(socket, &id) {
                eprintln!("skiff: {e:#}");
            }
            if let Ok(exe) = std::env::current_exe() {
                let _ = skiff_client::skipper::start_watch(socket, &exe, &id, true);
            }
            let pane = if found.created || found.typed { crate::skipper::ready(&c, &id).await? } else { found.session };
            let step = add_step(db, file, socket, s, run, &pane, prompt, None)?;
            deliver(socket, db, &step, None).await
        }
        (Some("skipper"), Some(o)) => {
            // As `skiff ledger handoff`: a project whose fleet has a running
            // fleet Skipper hands off to the fleet Skipper.
            let cfg = skiff_core::config::load()?;
            let all = c.list_sessions().await?;
            let mut stand_in = None;
            let (fleet, project) = match skipper::scope_fleet(o) {
                // A fleet Skipper that does not run, in a fleet that runs
                // project Skippers: the project's own Skipper takes it.
                Some(f) => match skipper::fleet_stand_in(&cfg, &all, f, s.project.as_deref()) {
                    Some(p) => {
                        stand_in = Some(format!("The {f} Skipper is not running: sent to the {p} Skipper"));
                        (None, p)
                    }
                    None => (Some(f.to_string()), String::new()),
                },
                None => (skipper::commanding_fleet(&cfg, &all, o).map(str::to_string), o.to_string()),
            };
            let (ps, key, scope) = match fleet {
                // A hand-off cannot stop agents: project Skippers in the fleet fail the run.
                Some(f) => (crate::skipper::start_fleet(socket, &c, &f, crate::skipper::Over::Refuse).await?.skipper, skipper::fleet_scope(&f), skipper::Scope::Fleet(f)),
                None => (crate::skipper::start_project(socket, &c, &project).await?, project.clone(), skipper::Scope::Project(project)),
            };
            let step = add_step(db, file, socket, s, run, &ps.session, prompt, Some(&key))?;
            let prepare = async {
                if let Some(n) = &stand_in {
                    db.execute(&format!("UPDATE tasks SET ref = ?2, updated_at = {NOW} WHERE id = ?1"), params![step.id, n])?;
                    eprintln!("skiff: {n}");
                }
                if !ps.created {
                    return Ok(None);
                }
                let first = skipper::first_message(&cfg, &scope)?;
                crate::skipper::ready(&c, &ps.session.id).await?;
                Ok(Some(format!("{first} Then take this hand-off. {}", message(&step))))
            }.await;
            let text = match prepare {
                Ok(text) => text,
                Err(e) => return step_outcome(db, &step, Err(e)),
            };
            deliver(socket, db, &step, text).await
        }
        (t, _) => bail!("the target {} is not known", t.unwrap_or("none")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_reads_across_upgrade() -> Result<()> {
        use skiff_client::ledger::open_read;

        let dir = std::env::temp_dir().join(format!("skiff-schedule-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        let file = dir.join("ledger.db");
        let db = Connection::open(&file)?;
        db.execute_batch(super::super::schema::TASKS)?;
        // Version 16 ended at last_skip_at.
        let (base, _) = sched::SCHEDULES.split_once(",\n  continuous").unwrap();
        db.execute_batch(&format!("{base});
            PRAGMA user_version = 16;
            INSERT INTO schedules (uid,name,cron,command,created_at)
                VALUES ('s1','nightly','@daily','true',{NOW});
            INSERT INTO tasks (uid,task,sent_at,state,updated_at,schedule)
                VALUES ('r1','nightly',{NOW},'pending',{NOW},'s1');"))?;
        drop(db);

        let db = open_read(&file)?;
        let list = sched::summaries(&db, &dir, Some(&[]), 20)?;
        assert_eq!(list.len(), 1);
        let old = find(&db, "nightly")?;
        assert_eq!(list[0].schedule, old);
        assert_eq!(find(&db, "s1")?, old);
        assert!(!old.continuous && !old.bounded());
        assert_eq!(old.run_count, 1);
        assert!(list[0].open);
        assert_eq!(list[0].last, Some(sched::PENDING));
        assert_eq!(db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?, 16);
        drop(db);

        let db = open_at(&file)?;
        assert_eq!(find(&db, "s1")?, old);
        db.execute_batch("UPDATE schedules SET continuous=1, max_runs=4, run_count=3, phase='verify';
            PRAGMA user_version = 16;")?;
        drop(db);
        let db = open_read(&file)?;
        let current = find(&db, "nightly")?;
        assert!(current.continuous);
        assert_eq!((current.max_runs, current.run_count), (Some(4), 3));
        let list = sched::summaries(&db, &dir, Some(&[]), 20)?;
        assert_eq!(list[0].schedule, current);
        assert_eq!(list[0].last, Some(sched::RUNNING));
        drop(db);

        let db = Connection::open(&file)?;
        db.execute_batch("ALTER TABLE schedules DROP COLUMN continuous")?;
        assert!(sched::list(&db).is_err());
        assert!(sched::get(&db, "s1").is_err());
        drop(db);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    /// A schedule has one open run at most: a run that is sent or pending
    /// blocks the next, and a done one does not.
    #[test]
    fn an_open_run_blocks_the_next() {
        let dir = std::env::temp_dir().join(format!("skiff-schedule-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ledger.db");
        let mut db = open_at(&file).unwrap();
        db.execute(&format!("INSERT INTO schedules (uid, name, cron, command, created_at) VALUES ('s1', 'nightly', '* * * * *', 'true', {NOW})"), []).unwrap();
        let s = sched::get(&db, "nightly").unwrap().unwrap();
        let open = |db: &Connection| sched::summary(db, &dir, find(db, "s1").unwrap(), Some(&[]), 1).unwrap().open;
        assert!(!open(&db), "no run yet");
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        let run = start_run(&tx, &file, &s).unwrap();
        tx.commit().unwrap();
        assert!(open(&db), "a sent run is open");
        // The gate an edit during a run relies on: an edited schedule gets no second run.
        db.execute("UPDATE schedules SET cron = '*/5 * * * *', max_runs = 9 WHERE uid = 's1'", []).unwrap();
        let edited = find(&db, "s1").unwrap();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        assert!(matches!(advance(&tx, &file, &edited, Some(&[]), true).unwrap(), Action::Hold));
        assert!(start_run(&tx, &file, &edited).is_err(), "a second run started");
        drop(tx);
        db.execute("UPDATE tasks SET state = 'pending' WHERE uid = ?1", [&run]).unwrap();
        assert!(open(&db), "a pending run is open");
        let r = one(&db, &run).unwrap();
        finish(&mut db, &r, SUCCEEDED, Some("exit 0")).unwrap();
        assert!(!open(&db), "a done run is not");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edited_step_survives_send_refusal_and_failure_cleanup() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("skiff-step-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        let file = dir.join("ledger.db");
        let mut db = open_at(&file)?;
        db.execute(&format!("INSERT INTO schedules (uid, name, cron, command, created_at) VALUES ('s1', 'nightly', '* * * * *', 'true', {NOW})"), [])?;
        let s = find(&db, "s1")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let uid = start_run(&tx, &file, &s)?;
        tx.commit()?;
        let run = one(&db, &uid)?;
        let pane = serde_json::from_value(serde_json::json!({
            "id":"p1", "label":"p1", "role":"agent", "cwd":"/", "command":"agent", "args":[],
            "state":"idle", "cols":80, "rows":24, "unread":false, "started_at":1
        }))?;
        let step = add_step(&mut db, &file, &dir, &s, &run, &pane, "original".into(), None)?;
        db.execute("UPDATE tasks SET task='edited' WHERE id=?1", [step.id])?;
        for err in [check_send(&db, &step).unwrap_err(), anyhow::anyhow!("send failed")] {
            let result = step_outcome(&db, &step, Err(err));
            after_send(&mut db, &run, result)?;
            assert_eq!(one(&db, &uid)?.state, "pending");
            let current = one(&db, &step.uid)?;
            assert_eq!((current.state.as_str(), current.task.as_str()), ("pending", "edited"));
            assert!(current.reported_at.is_none());
        }
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn last_run_queues_one_series_report_with_either_report_setting() -> Result<()> {
        use super::super::outbox;

        for report in [false, true] {
            let dir = std::env::temp_dir().join(format!("skiff-series-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir)?;
            let file = dir.join("ledger.db");
            let mut db = open_at(&file)?;
            db.execute(&format!("INSERT INTO schedules (uid,name,cron,command,max_runs,report,created_at)
                VALUES ('s1','build','@monthly','true',2,?1,{NOW})"), [report])?;
            let start = |db: &mut Connection, at: &str| -> Result<Row> {
                let tx = db.transaction()?;
                let uid = start_run(&tx, &file, &find(&tx, "s1")?)?;
                tx.execute("UPDATE tasks SET sent_at=?2 WHERE uid=?1", params![uid, at])?;
                tx.commit()?;
                one(db, &uid)
            };
            let first = start(&mut db, "2026-01-01T00:00:00Z")?;
            db.execute(&format!("UPDATE schedules SET paused_at={NOW}"), [])?;
            finish(&mut db, &first, SUCCEEDED, None)?;
            assert!(outbox::waiting(&db, GRAND)?.is_empty());
            db.execute("UPDATE schedules SET paused_at=NULL", [])?;
            let last = start(&mut db, "2026-02-01T00:00:00Z")?;
            assert!(outbox::waiting(&db, GRAND)?.is_empty());
            let s = find(&db, "s1")?;
            finish(&mut db, &last, if report { FAILED } else { SUCCEEDED }, None)?;
            assert!(!complete(&db, &s, &last, None)?, "stale settlement");
            let notes = outbox::waiting(&db, GRAND)?;
            assert_eq!(notes.len(), 1);
            let note = &notes[0];
            assert!(note.key.is_none(), "one-shot watcher note");
            let counts = if report { "1 succeeded, 1 failed" } else { "2 succeeded, 0 failed" };
            for part in ["build", "2 of 2", counts, &first.sent_at, &last.sent_at, "skiff schedule show build --json"] {
                assert!(note.text.contains(part), "{}", note.text);
            }
            drop(db);
            std::fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    /// A schedule that does not report to Admiral: the agent step of a run
    /// that succeeds closes done and reported, so no one hears of it. The
    /// step of a run that failed stays not reported, for Admiral.
    #[test]
    fn a_quiet_run_that_succeeds_closes_reported_and_a_failed_one_does_not() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("skiff-schedule-quiet-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("ledger.db");
        let mut db = open_at(&file)?;
        db.execute(&format!("INSERT INTO schedules (uid,name,cron,target,owner,report,created_at)
            VALUES ('s1','triage','@monthly','skipper','web',0,{NOW})"), [])?;
        assert!(!find(&db, "s1")?.report);
        // One run with its hand-off, as the Skipper left it.
        let mut run_with = |db: &mut Connection, outcome: Option<&str>| -> Result<String> {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let s = find(&tx, "s1")?;
            let run = start_run(&tx, &file, &s)?;
            tx.execute(&format!("INSERT INTO tasks (uid,kind,parent,project,task,sent_at,state,updated_at,owner,outcome)
                VALUES (?1,'handoff',?2,'web','t',{NOW},'done',{NOW},'grand',?3)"), params![format!("h{run}"), run, outcome])?;
            tx.execute(&format!("UPDATE tasks SET state='done', reported_at={NOW} WHERE uid=?1"), [&run])?;
            tx.execute("UPDATE schedules SET phase='settle' WHERE uid='s1'", [])?;
            tx.commit()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let s = find(&tx, "s1")?;
            execution::settle(&tx, &s, Some(&[]), true)?;
            tx.commit()?;
            Ok(format!("h{run}"))
        };
        let quiet = run_with(&mut db, None)?;
        assert!(super::super::quiet_steps(&db)?.contains(&quiet));
        let step = one(&db, &quiet)?;
        assert!(step.reported_at.is_some() && step.outcome.as_deref() == Some(SUCCEEDED));
        assert!(super::super::handed_back(&db)?.is_empty(), "Admiral hears of a quiet run that succeeded");
        let failed = run_with(&mut db, Some(FAILED))?;
        assert!(one(&db, &failed)?.reported_at.is_none());
        assert_eq!(super::super::handed_back(&db)?.iter().map(|r| r.uid.clone()).collect::<Vec<_>>(), [failed]);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn continuous_admission_counts_manual_starts_and_waits_for_verification() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("skiff-schedule-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("ledger.db");
        let mut db = open_at(&file)?;
        db.execute(&format!("INSERT INTO schedules (uid,name,cron,command,continuous,max_runs,goal_check,created_at)
            VALUES ('s1','build','@monthly','true',1,2,'test -f ready',{NOW})"), [])?;
        let admit = |db: &mut Connection, manual| -> Result<Action> {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let s = find(&tx, "s1")?;
            let action = advance(&tx, &file, &s, Some(&[]), manual)?;
            tx.commit()?;
            Ok(action)
        };
        let Action::Start(uid) = admit(&mut db, true)? else { panic!() };
        assert!(matches!(admit(&mut db, true)?, Action::Hold));
        let run = one(&db, &uid)?;
        finish(&mut db, &run, SUCCEEDED, Some("exit 0"))?;
        drop(db);
        let mut db = open_at(&file)?;
        assert!(matches!(admit(&mut db, true)?, Action::Hold));
        let s = find(&db, "s1")?;
        assert_eq!(s.run_count, 1);
        assert!(sched::summary(&db, &dir, s.clone(), Some(&[]), 1)?.open);
        assert!(complete(&db, &s, &run, Some("exit 1"))?);
        let Action::Start(next) = admit(&mut db, false)? else { panic!() };
        assert!(!complete(&db, &s, &run, Some("exit 0"))?, "stale check");
        let s = find(&db, "s1")?;
        assert_eq!((s.run_count, s.last_check.as_deref()), (2, Some("exit 1")));
        let run = one(&db, &next)?;
        finish(&mut db, &run, SUCCEEDED, Some("exit 0"))?;
        assert!(!complete(&db, &s, &run, Some("exit 1"))?);
        assert!(matches!(admit(&mut db, true)?, Action::Hold));
        assert_eq!(find(&db, "s1")?.stop_reason.as_deref(), Some("limit"));
        drop(db);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    /// A field given for a target the schedule does not use is refused. A
    /// field kept from before is cleared when an edit changes the target.
    #[test]
    fn a_field_the_target_does_not_use_is_refused_and_an_old_one_cleared() {
        let spec = |f: fn(&mut ScheduleSpec)| {
            let mut s = ScheduleSpec { cron: Some("@daily".into()), command: Some("true".into()), ..Default::default() };
            f(&mut s);
            s
        };
        let err = |f: fn(&mut ScheduleSpec)| apply(&mut Draft::default(), spec(f)).unwrap_err().to_string();
        assert!(err(|s| s.pane = Some("build".into())).contains("--pane is for --to pane"));
        assert!(err(|s| s.task_type = Some("review".into())).contains("--type is for --to type"));
        assert!(err(|s| {
            s.to = Some(ScheduleTarget::Pane);
            s.skipper = Some("grand".into());
        })
        .contains("--skipper is for --to skipper"));
        assert!(err(|s| s.gate = Some(ScheduleGate::OnFail)).contains("--gate"));
        let mut d = Draft::default();
        apply(&mut d, spec(|s| {
            s.to = Some(ScheduleTarget::Pane);
            s.pane = Some("build".into());
            s.gate = Some(ScheduleGate::OnFail);
        }))
        .unwrap();
        assert_eq!((d.pane.as_deref(), d.gate.as_deref()), (Some("build"), Some("on-fail")));
        // An edit to another target clears the old pane and gate; empty text clears too.
        apply(&mut d, ScheduleSpec { to: Some(ScheduleTarget::None), pane: Some(String::new()), ..Default::default() }).unwrap();
        assert_eq!((d.target.as_deref(), d.pane.as_deref(), d.gate.as_deref()), (None, None, None));
    }

    /// The gate decides whether the agent step runs after the command.
    #[test]
    fn the_gate_reads_the_command() {
        let open = gate;
        assert!(!open(Some("on-fail"), true, true));
        assert!(open(Some("on-fail"), false, false));
        assert!(!open(Some("on-output"), false, false));
        assert!(open(Some("on-output"), true, true));
        assert!(open(None, true, false));
        let mut run = crate::watch::tests::row(1, "u1", "aaaa1111", "sent", None);
        run.reference = Some("exit 101".into());
        assert_eq!(command_outcome(&run), FAILED);
        run.reference = Some("exit 0".into());
        assert_eq!(command_outcome(&run), SUCCEEDED);
    }
}

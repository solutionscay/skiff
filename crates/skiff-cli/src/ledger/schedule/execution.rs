//! Decide under an immediate transaction. Run commands and send prompts
//! only after commit. The active run owns the schedule through verification.
use anyhow::{Context, Result};
use rusqlite::{params, Connection, Transaction};
use skiff_client::ledger::{add_note, Row, FAILED, GRAND, INTERRUPTED_OUTCOME, SUCCEEDED, UNOBSERVED};
use skiff_client::schedule::{self as sched, cron, Schedule};
use skiff_client::skipper;
use skiff_core::session::{SessionInfo, SessionState};
use std::path::Path;

use super::super::schema::NOW;
use super::{now, start_run, LATE};

pub(super) enum Action {
    Hold,
    Start(String),
    Dispatch(String),
    Retry(String),
}

pub(super) fn phase(db: &Connection, s: &Schedule) -> Result<Option<String>> {
    Ok(db.query_row("SELECT phase FROM schedules WHERE id=?1", [s.id], |r| r.get(0))?)
}

pub(super) fn stop(db: &Connection, s: &Schedule, why: &str) -> Result<()> {
    db.execute(
        &format!("UPDATE schedules SET paused_at=coalesce(paused_at,{NOW}), stop_reason=?2, next_at=NULL WHERE id=?1"),
        params![s.id, why],
    )?;
    Ok(())
}

/// Commit one settlement. A negative answer is a valid check. Shell launch
/// errors, missing commands, signals and timeouts cannot answer the question.
pub(super) fn complete(db: &Connection, s: &Schedule, run: &Row, check: Option<&str>) -> Result<bool> {
    let failed = s.bounded() && run.ended_badly();
    if db.execute(
        "UPDATE schedules SET active_run=NULL, phase=NULL, worker=NULL,
        last_check=coalesce(?3,last_check), failures=CASE WHEN ?4 THEN failures+1 ELSE 0 END
        WHERE id=?1 AND active_run=?2",
        params![s.id, run.uid, check, failed],
    )? != 1
    {
        return Ok(false);
    }
    // A manual pause can arrive while the goal check runs.
    let (failures, paused): (i64, bool) = db.query_row(
        "SELECT failures, paused_at IS NOT NULL FROM schedules WHERE id=?1",
        [s.id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let reached = s.max_runs.filter(|&limit| s.run_count >= limit);
    let reason = match check {
        Some("exit 0") => "goal",
        Some(v) if !v.starts_with("exit ") || matches!(v, "exit 126" | "exit 127") => "error",
        _ if reached.is_some() => "limit",
        _ if s.bounded() && failures >= 3 => "failures",
        _ => return Ok(true),
    };
    stop(db, s, reason)?;
    // Only the transaction that cleared active_run can queue this one-shot
    // watcher note. Pausing or editing the limit never queues a report.
    if let Some(limit) = reached.filter(|_| !paused) {
        completion_note(db, s, limit)?;
    }
    Ok(false)
}

/// Count run rows only. An agent step belongs to its run, and the schedule
/// page keeps only the most recent runs.
fn completion_note(db: &Connection, s: &Schedule, limit: i64) -> Result<()> {
    let (total, failed, first, last): (i64, i64, String, String) = db.query_row(
        "SELECT count(*), count(*) FILTER (WHERE outcome IN (?2, ?3, ?4)), min(sent_at), max(sent_at)
         FROM tasks WHERE schedule = ?1",
        params![s.uid, FAILED, INTERRUPTED_OUTCOME, UNOBSERVED],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let mut text = format!("Schedule {} completed. {} of {limit} runs done. ", s.name, s.run_count);
    if total < s.run_count {
        text.push_str(&format!("Counts and times cover the {total} runs still in the ledger. "));
    }
    text.push_str(&format!(
        "{} succeeded, {failed} failed. First run {first}, last run {last}. Each run has a folder under results/ beside the ledger. See skiff schedule show {} --json for recent result paths.",
        total - failed, s.name
    ));
    add_note(db, &text)
}

/// The run `run` succeeded, and its schedule does not report to Admiral: its
/// agent step closes done and reported. Nobody has to read it, and it never
/// shows as not reported. A run that did not succeed does not come here.
fn close_quiet(db: &Connection, run: &str) -> Result<()> {
    db.execute(
        &format!(
            "UPDATE tasks SET state='done', outcome=coalesce(outcome,'{SUCCEEDED}'), reported_at=coalesce(reported_at,{NOW}), updated_at={NOW}
             WHERE parent=?1 AND (state='sent' OR (state='done' AND reported_at IS NULL))"
        ),
        [run],
    )?;
    Ok(())
}

pub(super) fn settle(db: &Transaction, s: &Schedule, all: Option<&[SessionInfo]>, manual: bool) -> Result<Option<Action>> {
    let Some(stage) = phase(db, s)? else { return Ok(None) };
    let (uid, worker, before): (String, Option<i32>, Option<i64>) =
        db.query_row("SELECT active_run,worker,turn_seq FROM schedules WHERE id=?1", [s.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let Some((mut run, kids)) = sched::runs(db, &s.uid, 1)?.pop().filter(|(r, _)| r.uid == uid) else {
        db.execute("UPDATE schedules SET phase=NULL,worker=NULL,active_run=NULL WHERE id=?1", [s.id])?;
        stop(db, s, "error")?;
        return Ok(Some(Action::Hold));
    };
    match stage.as_str() {
        // A launch can be lost between commit and spawn. Only one fire
        // process can claim either ready state.
        "ready" => {
            return Ok(Some(if manual || waiting(s, all)? { Action::Hold } else { Action::Dispatch(uid) }));
        }
        "verify" if manual => return Ok(Some(Action::Hold)),
        "pending" => {
            if manual
                || all.is_none()
                || kids.iter().any(|k| {
                    k.pane_id
                        .as_deref()
                        .and_then(|p| skiff_client::ledger::session_of(all?, p))
                        .is_some_and(|p| p.turn.open || matches!(p.state, SessionState::Working | SessionState::Waiting))
                })
            {
                return Ok(Some(Action::Hold));
            }
            db.execute("UPDATE schedules SET phase='sending', worker=?2 WHERE id=?1", params![s.id, std::process::id()])?;
            return Ok(Some(Action::Retry(uid)));
        }
        "settle" | "verify" => {}
        _ => {
            // Never replay a command or delivery with an unknown outcome.
            if let Some(pid) = worker.filter(|pid| *pid > 0) {
                // SAFETY: signal zero checks process existence only.
                if unsafe { libc::kill(pid, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                    db.execute(
                        &format!(
                            "UPDATE tasks SET state='done', outcome='failed', updated_at={NOW}, ref='scheduler worker exited' WHERE uid=?1"
                        ),
                        [&uid],
                    )?;
                    db.execute(&format!("UPDATE tasks SET state='blocked', updated_at={NOW} WHERE parent=?1 AND state='pending'"), [&uid])?;
                    db.execute(
                        "UPDATE schedules SET phase='settle', worker=NULL,
                        last_check=CASE WHEN phase='checking' THEN 'check worker exited' ELSE last_check END WHERE id=?1",
                        [s.id],
                    )?;
                    stop(db, s, "error")?;
                }
            }
            return Ok(Some(Action::Hold));
        }
    }
    let status = sched::run_status_with_turn(&run, &kids, all, s.bounded(), before);
    if sched::is_open(status) {
        return Ok(Some(Action::Hold));
    }
    let outcome = if status == FAILED { FAILED } else { SUCCEEDED };
    if run.outcome.as_deref() != Some(outcome) {
        db.execute(&format!("UPDATE tasks SET outcome=?2, updated_at={NOW} WHERE uid=?1"), params![uid, outcome])?;
        run.outcome = Some(outcome.into());
    }
    if outcome == SUCCEEDED && !s.report {
        close_quiet(db, &uid)?;
    }
    if s.goal_check.is_some() {
        db.execute("UPDATE schedules SET phase='verify' WHERE id=?1", [s.id])?;
        return Ok(Some(Action::Dispatch(uid)));
    }
    Ok((!complete(db, s, &run, None)?).then_some(Action::Hold))
}

pub(super) fn advance(db: &Transaction, file: &Path, s: &Schedule, all: Option<&[SessionInfo]>, manual: bool) -> Result<Action> {
    if s.paused_at.is_some() || s.stop_reason.is_some() {
        return Ok(Action::Hold);
    }
    let t = now();
    let due = if manual || s.continuous {
        true
    } else {
        let slot = s.next_at.as_deref().and_then(cron::parse_utc);
        if slot.is_none_or(|at| at <= t) {
            let next = cron::Cron::parse(&s.cron).ok().context("invalid schedule time")?.next_after(t).map(cron::utc);
            db.execute("UPDATE schedules SET next_at=?2 WHERE id=?1", params![s.id, next])?;
        }
        slot.is_some_and(|at| at <= t && t - at <= LATE)
    };
    if let Some(action) = settle(db, s, all, manual)? {
        if due && !manual && !s.continuous && phase(db, s)?.is_some() {
            skip(db, s)?;
        }
        return Ok(action);
    }
    if s.max_runs.is_some_and(|limit| s.run_count >= limit) {
        stop(db, s, "limit")?;
        return Ok(Action::Hold);
    }
    if !due {
        return Ok(Action::Hold);
    }
    if waiting(s, all)? {
        if !manual && !s.continuous {
            skip(db, s)?;
        }
        return Ok(Action::Hold);
    }
    Ok(Action::Start(start_run(db, file, s)?))
}

fn skip(db: &Connection, s: &Schedule) -> Result<()> {
    db.execute(&format!("UPDATE schedules SET skipped=skipped+1,last_skip_at={NOW} WHERE id=?1"), [s.id])?;
    Ok(())
}

/// Check a reused target before admitting a run, including a command that
/// would otherwise execute before the delivery gate sees the waiting pane.
fn waiting(s: &Schedule, all: Option<&[SessionInfo]>) -> Result<bool> {
    let Some(all) = all else {
        return Ok(matches!(s.target.as_deref(), Some("pane" | "skipper")));
    };
    let pane = match s.target.as_deref() {
        Some("pane") => s.pane.as_deref().and_then(|name| crate::resolve::session(all, name).ok()),
        Some("skipper") => match s.owner.as_deref() {
            Some(GRAND) | None => all.iter().find(|p| p.coordinator),
            Some(owner) => {
                let cfg = skiff_core::config::load()?;
                // A fleet Skipper that does not run hands to a project Skipper.
                let owner = skipper::scope_fleet(owner)
                    .and_then(|f| skipper::fleet_stand_in(&cfg, all, f, s.project.as_deref()))
                    .unwrap_or_else(|| owner.to_owned());
                let owner = owner.as_str();
                skipper::commanding_fleet(&cfg, all, owner)
                    .and_then(|f| skipper::find_fleet(all, f))
                    .or_else(|| skipper::find_project(all, owner))
            }
        },
        _ => None,
    };
    Ok(pane.is_some_and(|p| p.state == SessionState::Waiting))
}

//! `skiff ledger`: the Skiff agent's task record, a SQLite file in its folder.
//! The agent reads and writes it through these commands only, so a bad edit,
//! a compaction or a second writer cannot break it.

use std::path::Path;

use anyhow::Result;
use rusqlite::Connection;

use crate::LedgerCmd;
use skiff_client::ledger::auto_close;
pub use skiff_client::ledger::{path, Row, GRAND, SUCCEEDED};

mod brief;
mod commands;
mod delivery;
mod evidence;
mod flush;
pub mod outbox;
mod paths;
mod read;
pub mod schedule;
mod schema;
mod write;

pub use delivery::{end_reports, end_reports_uncertain, start_reports, Evidence};
pub use paths::results_dir;
use paths::{label, make_work_folder, new_uid, result_in, work_folder};
pub(crate) use read::{
    gone_unreported, handed_back, quiet_steps, handoffs_ready_in, open_tasks, open_tasks_in, plan_tasks, sweep_in, unreported, Ready,
};
#[cfg(test)]
use read::{close_gone_in, open_tasks_at, sweep, unreported_at};
pub(crate) use schema::identity;
pub use schema::{full, low};
use schema::NOW;
#[cfg(test)]
use schema::{OWNER, TASKS, UIDS};
#[cfg(test)]
use skiff_client::ledger::{OPEN, VERSION, WORKING};
pub use write::claim;
pub(crate) use write::{scope, sending, Scope};
pub(crate) use commands::Inserted;
#[cfg(test)]
use write::*;
#[cfg(test)]
use read::{container, keep, one, rank, stale, tree, View};
#[cfg(test)]
use rusqlite::params;
#[cfg(test)]
use skiff_client::ledger::{heads, mark_live, roll_up, rows, GONE};
#[cfg(test)]
use skiff_core::session::SessionInfo;
#[cfg(test)]
use skiff_core::state;
#[cfg(test)]
use std::path::PathBuf;

/// The exit code of `skiff ledger` when the ledger's disk is full.
pub const FULL: i32 = 13;

fn open() -> Result<Connection> {
    schema::open()
}

pub(crate) fn open_at(file: &Path) -> Result<Connection> {
    schema::open_at(file)
}

/// Refuses unless Admiral, or the person in a shell pane, calls: for
/// `skiff skipper takeover`, which changes a Skipper's rows.
pub(crate) async fn check_admiral(socket: &Path) -> Result<()> {
    let db = open()?;
    match write::check_writer(socket, &db, false).await? {
        write::Caller::Project(_) => anyhow::bail!("only {} takes a Skipper over", skiff_client::ledger::main_name()),
        write::Caller::Grand | write::Caller::Person => Ok(()),
    }
}

/// After `skiff interrupt` stopped the turn of `s`: each task open in that
/// pane (sent or blocked) that the caller owns closes as done, outcome
/// interrupted, and reported. A caller that may not change the ledger, or
/// no ledger, changes nothing.
pub async fn interrupted(socket: &Path, s: &skiff_core::session::SessionInfo, person: bool) -> Result<()> {
    let file = path()?;
    if !file.exists() {
        return Ok(());
    }
    let mut db = open_at(&file)?;
    let _lock = write::pane_lock(&file, &s.id)?;
    let open = skiff_client::ledger::rows(&db, "WHERE kind = 'task' AND state IN ('sent', 'blocked')", None)?;
    let held: Vec<Row> = open.into_iter().filter(|r| r.socket_other_than(socket).is_none() && r.pane_id.as_deref().is_some_and(|p| s.id.starts_with(p))).collect();
    if held.is_empty() {
        return Ok(());
    }
    let caller = match write::check_writer(socket, &db, person).await {
        Ok(c) => c,
        Err(e) => {
            for r in &held {
                eprintln!("skiff: task {} stays {}: {e:#}", r.uid, r.state);
            }
            return Ok(());
        }
    };
    let (mine, others): (Vec<Row>, Vec<Row>) = held.into_iter().partition(|r| caller.check(r).is_ok());
    for r in &others {
        eprintln!("skiff: task {} stays {}: it is {}'s", r.uid, r.state, write::who(&r.owner));
    }
    write::replace(&mut db, &mine, "interrupted")
}

pub(crate) fn send_generation(s: &skiff_core::session::SessionInfo) -> Result<i64> {
    skiff_client::ledger::gen(s).ok_or_else(|| write::refused("changed", "the session has no start time to check. Nothing was sent".into()))
}

pub(crate) fn refusal_reason(e: &anyhow::Error) -> Option<&'static str> {
    e.chain().find_map(|c| c.downcast_ref::<write::Refusal>()).map(|r| r.reason)
}

/// A conflict can leave the ledger state different from the delivery outcome.
pub(crate) fn conflict_delivery(reason: Option<&str>) -> Option<&'static str> {
    match reason {
        Some("changed_after_delivery") => Some("sent"),
        Some("changed_after_input") => Some("blocked"),
        _ => None,
    }
}

/// Runs one `skiff ledger` command. After a command that writes, work that no
/// row holds open closes by itself (see [`auto_close`]).
/// `new --task --json` keeps stdout to its one JSON document: the lines
/// `add` and `send` print go to stderr then.
static TO_STDERR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn lines_to_stderr() {
    TO_STDERR.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// A line `add` or `send` prints for its caller.
pub(crate) fn say(line: &str) {
    if TO_STDERR.load(std::sync::atomic::Ordering::Relaxed) {
        eprintln!("{line}");
    } else {
        println!("{line}");
    }
}

/// The exit code: `send`'s for `send` and `add --send`, else 0.
pub async fn run(socket: &Path, cmd: LedgerCmd, person: bool) -> Result<i32> {
    if !json_mode(&cmd) {
        return run_adding(socket, cmd, person, &mut None).await;
    }
    // `--json`: stdout ends with one line for the client, from the row as
    // it was inserted. Session names and stop results go to stderr.
    lines_to_stderr();
    let mut inserted = None;
    let result = run_adding(socket, cmd, person, &mut inserted).await;
    Ok(json_end(inserted.as_ref(), result))
}

/// `add`, `handoff` or `send` with `--json`.
pub(crate) fn json_mode(cmd: &LedgerCmd) -> bool {
    matches!(cmd, LedgerCmd::Add { json: true, .. } | LedgerCmd::Handoff { json: true, .. } | LedgerCmd::Send { json: true, .. })
}

/// Ends a `--json` command: the error on stderr, as `main` prints it, and
/// the JSON line on stdout. The exit code maps as in `main`: a full disk
/// is [`FULL`], another error 1.
pub(crate) fn json_end(inserted: Option<&Inserted>, result: Result<i32>) -> i32 {
    let (code, error, reason) = match &result {
        Ok(code) => (*code, None, None),
        Err(e) => {
            let (code, line) = match full(e) {
                Some(full) => (FULL, full),
                None => (1, format!("{e:#}")),
            };
            eprintln!("skiff: {line}");
            (code, Some(line), refusal_reason(e))
        }
    };
    let (uid, pane, generation) = match inserted {
        Some(i) => (Some(i.uid.as_str()), i.pane.as_deref(), i.generation),
        None => (None, None, None),
    };
    println!("{}", serde_json::json!({ "uid": uid, "pane": pane, "generation": generation, "code": code, "error": error, "reason": reason, "delivery": conflict_delivery(reason) }));
    code
}

/// [`run`], and the uid of the row this call added, also when it fails
/// after the insert. `None`: it added no row.
pub(crate) async fn run_adding(socket: &Path, cmd: LedgerCmd, person: bool, inserted: &mut Option<Inserted>) -> Result<i32> {
    let writes = !matches!(cmd, LedgerCmd::Ls { .. } | LedgerCmd::Show { .. } | LedgerCmd::Dir { .. } | LedgerCmd::Brief { .. } | LedgerCmd::Stale { .. });
    if writes {
        if let Some(low) = schema::low() {
            eprintln!("skiff: warning: {low}");
        }
    }
    let code = commands::run_one(socket, cmd, person, inserted).await?;
    if writes {
        for r in auto_close(&mut open()?)? {
            eprintln!("skiff: closed {} {}: every task in it is closed", r.kind, r.uid);
        }
    }
    Ok(code)
}

#[cfg(test)]
mod tests;

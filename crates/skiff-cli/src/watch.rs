//! `skiff watch`: follows the panes of the open tasks in the Skiff agent's
//! ledger, for that agent and for each project or fleet Skipper. The app
//! starts it with the agent's session and it stops when no Skipper runs.
//!
//! Each step reads the ledger and the session list and derives the facts
//! that are true now (see [`state::Watcher::facts`]): a pane idle after a
//! turn, an idle pane with a pending task, a pane that exited, restarted or
//! is gone, a plan whose tasks all ended, a hand-off a Skipper reported, a
//! hand-off ready to report. skiffd counts each pane's turns, so a turn's
//! end is read from the count, not from an event.
//!
//! The facts go into the outbox, a table in the ledger (see
//! [`skiff_client::ledger::OUTBOX`]). A fact has a key and is told once
//! while it is true. A row leaves the wait only when a turn started after
//! the message that carried it. So a watcher restart, a new build, a skiffd
//! reload and a long hold lose no fact and repeat none. One case can repeat
//! a message: the watcher ends between the Enter and the mark in the
//! ledger. A line's uids make acting on it twice harmless.
//!
//! The rows that wait for one Skipper go in as one message, one paste and
//! one Enter, when the Skipper is idle, the person has no draft in its pane
//! and has not typed there for 5 s (see [`runtime::hold`]). skiffd says all
//! three; no screen is read. A message that waits is logged with its
//! reason, and shows in the app after a minute.
//!
//! A pane that waits notifies the person. The agent gets nothing for it.

use std::{path::Path, time::Duration};

use anyhow::Result;
use skiff_core::session::SessionInfo;

use crate::resolve;

mod model;
mod runtime;
mod state;
mod terminal;

#[cfg(test)]
use crate::ledger;
#[cfg(test)]
use model::{message, MAX_BYTES, MAX_LINES};
pub use model::Options;
pub use runtime::hold;
#[cfg(test)]
use runtime::*;
#[cfg(test)]
use skiff_core::session::SessionState;
#[cfg(test)]
use state::*;
#[cfg(test)]
use std::fs::File;
pub use terminal::{desktop_notify, input_box_rows, read_rows, rows_above, rows_and_cursor, rows_of};

/// How often the ledger and the session list are read again without an event.
const TICK: Duration = Duration::from_secs(2);
/// How long the watcher waits for skiffd to come back: a reload, or a restart.
const RECONNECT_LIMIT: Duration = Duration::from_secs(600);
/// How long a new watcher waits for the lock, so an old one can finish.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// How long lines may wait for the agent before the app shows it.
const HELD_AFTER: Duration = Duration::from_secs(60);
/// Failed ledger reads in a row before the watcher reports a failure.
const LEDGER_FAILS: u32 = 3;
/// How old a new `skiff` file must be before the watcher runs it: a build
/// may still write it.
const SETTLE: Duration = Duration::from_secs(2);

/// The refusal for a session that is not a Skipper's, the grand Skipper's or
/// a project Skipper's, if it is not. A daemon older than 27 may not mark the
/// coordinator: `coordinator_known` is false then, and any session passes.
fn not_the_agent(all: &[SessionInfo], skipper: &str, coordinator_known: bool) -> Option<String> {
    let s = resolve::session(all, skipper).ok()?;
    (coordinator_known && !s.coordinator && s.skipper.is_none()).then(|| format!("skiff watch: {skipper} is not a Skipper's session"))
}

/// One line in the watcher's log. A line that cannot be written is dropped:
/// `println!` panics then, and a log on a full disk would end the watcher.
fn log(msg: impl std::fmt::Display) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{} {msg}", skiff_core::session::now_ms() / 1000);
}

/// Runs while a Skipper runs: the grand Skipper or a project Skipper. Exit
/// codes: 0 when none runs or another watcher runs; 1 when skiffd does not
/// come back; 2 when the session is not a Skipper's.
pub async fn watch(socket: &Path, o: Options) -> Result<i32> {
    runtime::run(socket, o).await
}

#[cfg(test)]
pub(crate) mod tests;

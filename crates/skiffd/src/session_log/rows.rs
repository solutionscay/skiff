//! What one session row and one transition row hold, read from a session's info.

use std::path::Path;

use skiff_core::session::{SessionInfo, SessionState};

use crate::log_text::clean_cut;

/// A wait's message is cut to this many characters, as in the daemon log.
const MAX_MSG: usize = 120;

pub(crate) const START: &str = "start";
pub(crate) const EXIT: &str = "exit";
pub(crate) const SHELL: &str = "shell";

/// An exit row's cause: the process ended, the session was removed while
/// it ran, or the daemon stopped and the session did not come back.
pub(crate) const CAUSE_EXIT: &str = "exit";
pub(crate) const CAUSE_KILL: &str = "kill";
pub(crate) const CAUSE_LOST: &str = "lost";
/// A `working` row's cause: the program says it works and prints nothing.
pub(crate) const CAUSE_STALLED: &str = "stalled";

/// The part of a row that makes it a change: its state, the cause of a wait
/// or an exit, and the kind of a reported block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub state: &'static str,
    pub cause: Option<String>,
    pub kind: Option<String>,
}

impl Key {
    pub fn start() -> Self {
        Self { state: START, cause: None, kind: None }
    }
}

/// One `transitions` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub session: String,
    pub at: u64,
    pub key: Key,
    pub msg: Option<String>,
    pub code: Option<i32>,
}

/// One `sessions` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionRow {
    pub id: String,
    pub started_at: u64,
    pub actor: Option<String>,
    pub agent: Option<String>,
    pub name: Option<String>,
    pub cwd: String,
}

/// The row a session's info says it is in now, without its time. `None`
/// for a done session: its exit row comes from its exit. `handed_off`: the
/// writer saw the wrapper hand this session's agent over to the shell.
pub(crate) fn observe(info: &SessionInfo, handed_off: bool) -> Option<(Key, Option<String>, Option<i32>)> {
    if info.state == SessionState::Done {
        return None;
    }
    if handed_off || agent_left(info) {
        return Some((Key { state: SHELL, cause: None, kind: None }, None, info.agent_exit));
    }
    let state = match info.state {
        SessionState::Working => "working",
        SessionState::Waiting => "waiting",
        SessionState::Idle => "idle",
        SessionState::Done => return None,
    };
    // A program that says it works but has printed nothing for 5 minutes
    // (`stalled`) stays `working`, with the cause `stalled`.
    let stalled = info.state == SessionState::Working && info.program_status.as_ref().is_some_and(|p| p.stalled);
    let cause = if stalled { Some(CAUSE_STALLED.to_owned()) } else { (info.state == SessionState::Waiting).then(|| info.waiting_cause.clone()).flatten() };
    let report = cause.as_deref() == Some("report");
    let status = info.program_status.as_ref().filter(|_| report);
    let kind = status.and_then(|s| s.kind.clone());
    let msg = status.and_then(|s| s.msg.as_deref()).map(|m| clean_cut(m, MAX_MSG)).filter(|m| !m.is_empty());
    Some((Key { state, cause, kind }, msg, None))
}

/// An agent this session ran is no longer in front: the shell or another
/// program is. A restored session that still offers to resume its agent is
/// a plain shell.
fn agent_left(info: &SessionInfo) -> bool {
    info.resume.is_none() && info.was.is_some() && !agent_in_front(info)
}

/// The agent the session last ran is the program in front.
pub(crate) fn agent_in_front(info: &SessionInfo) -> bool {
    info.was.as_ref().is_some_and(|w| info.foreground_program.as_deref() == Some(w.agent.as_str()))
}

/// `admiral`, `skipper:<scope>`, or none for a worker.
pub(crate) fn actor(info: &SessionInfo) -> Option<String> {
    if info.coordinator {
        return Some("admiral".into());
    }
    info.skipper.as_ref().map(|s| format!("skipper:{s}"))
}

/// The agent the session runs: the one seen in front, else the program in
/// front, else the launch command's name.
pub(crate) fn agent(info: &SessionInfo) -> Option<String> {
    info.was
        .as_ref()
        .map(|w| w.agent.clone())
        .or_else(|| info.foreground_program.clone())
        .or_else(|| Path::new(&info.command).file_name().map(|n| n.to_string_lossy().into_owned()))
        .filter(|a| !a.is_empty())
}

/// The name the tree shows: the one Skiff or the person gave, else the label.
pub(crate) fn name(info: &SessionInfo) -> Option<String> {
    info.name.clone().or_else(|| Some(info.label.clone())).filter(|n| !n.is_empty())
}

pub(crate) fn session_row(info: &SessionInfo) -> SessionRow {
    SessionRow {
        id: info.id.clone(),
        started_at: info.started_at,
        actor: actor(info),
        agent: agent(info),
        name: name(info),
        cwd: info.cwd.to_string_lossy().into_owned(),
    }
}

//! `session_log@1` (#306): the Host's session state log, as skiffd wrote it,
//! for one window of time.
use serde::{Deserialize, Serialize};

use crate::{HostId, HostLedgerRow};

/// The most transitions and sessions one reply holds, together.
pub const SESSION_LOG_MAX: usize = 20_000;

/// The reply to `session_log`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostSessionLog {
    /// The Host whose skiffd wrote the log.
    pub host_id: HostId,
    /// Each session that overlaps the window, oldest start first.
    pub sessions: Vec<LogSession>,
    /// Each transition in the window, oldest first, and before them each
    /// session's last transition before `from`: its state at the window's
    /// start.
    pub transitions: Vec<LogTransition>,
    /// The bound cut rows: the newest stay.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// With `truncated`: the reply holds all of `[covered_from, to]`, and
    /// each session's state at `covered_from`. Nothing before it. Absent
    /// from an older Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered_from: Option<u64>,
    /// The Host's `[sessions] log_days`: the log's retention, so the
    /// Recorder's reach. `0`: all rows stay. Absent from an older Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_days: Option<u32>,
    /// Asked with `tasks`: the ledger's work that overlaps the covered
    /// window, whole work heads with their rows, the newest first, at most
    /// [`SESSION_LOG_WORK`] heads in the room the state log leaves. Absent
    /// from an older Host, with no ledger, or when the ledger could not be
    /// read: the state log comes all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks: Option<Vec<HostLedgerRow>>,
    /// `tasks` holds only the newest work of the window: older work was cut.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tasks_truncated: bool,
    /// With `tasks`: the time of the oldest event the Host's event log
    /// keeps, Unix ms. A row's `changes` are whole from then on. Absent
    /// from an older Host, with no event log, or when it was not read: the
    /// rows have no `changes` then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes_from: Option<u64>,
}

/// The most work heads, with their tasks, that one reply's `tasks` holds.
pub const SESSION_LOG_WORK: i64 = 2_000;

/// One session of the log. A restored session keeps its id and has a new
/// `started_at`: the two together name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogSession {
    pub id: String,
    /// Unix ms; equal to the session's `started_at` and a ledger `pane_gen`.
    pub started_at: u64,
    /// Unix ms of its exit row; absent while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// `admiral`, `skipper:<scope>`, or absent for a worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// The agent it ran, such as `claude`, or the program it started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub cwd: String,
    /// The Host project that holds `cwd`, read from its config now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// One change of a session's state. Strings, so a client reads a value a
/// newer Host adds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogTransition {
    /// The session id. The session is the one with this id and the newest
    /// `started_at` at or before `at`.
    pub session: String,
    /// Unix ms.
    pub at: u64,
    /// `start`, `working`, `waiting`, `idle`, `shell` or `exit`.
    pub state: String,
    /// A wait's cause (`prompt`, `title`, `bell`, `report`) or an exit's
    /// (`exit`, `kill`, `lost`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    /// A reported block's kind: `permission`, `question`, `auth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// A reported block's message, cleaned and cut to 120 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
    /// An exit's code, or on `shell` the agent's exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
}

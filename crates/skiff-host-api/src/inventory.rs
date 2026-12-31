//! M1c read-only desktop inventory projection, not a session lifecycle model.
//! Paths are opaque UTF-8 host strings, not local filesystem handles. Defaults
//! and omission rules intentionally match the existing desktop JSON output.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    Working,
    Waiting,
    Idle,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Copy, Default)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Agent,
    Task,
    Server,
    #[default]
    Shell,
}

/// A session's turns: how many ended, whether one is open, and how the
/// last one ended ("done", "error", "stopped" or "quiet").
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Turn {
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    /// Unix ms, on the Host's clock. 0: none yet.
    #[serde(default)]
    pub started_at: u64,
    #[serde(default)]
    pub ended_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventorySession {
    pub id: String,
    pub label: String,
    pub role: Role,
    pub cwd: String,
    pub command: String,
    #[serde(default)]
    pub foreground_program: Option<String>,
    pub args: Vec<String>,
    pub state: SessionState,
    pub cols: u16,
    pub rows: u16,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub started_at: u64,
    #[serde(default)]
    pub last_output_at: u64,
    #[serde(default)]
    pub output_bytes: u64,
    #[serde(default)]
    pub away: Vec<Away>,
    #[serde(default)]
    pub was: Option<Was>,
    #[serde(default)]
    pub resume: Option<Was>,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub agent_exit: Option<i32>,
    #[serde(default)]
    pub peek: bool,
    /// The app run that opened this peek tool. `None` when it has gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peek_owner: Option<String>,
    #[serde(default)]
    pub interactive: bool,
    #[serde(default)]
    pub input_gen: u64,
    /// Unix ms of the last keys a person typed, on the Host's clock. `None`
    /// when no person typed since the session started.
    pub last_person_input_at: Option<u64>,
    /// Recent personal input on the Host clock. Only live Skippers and
    /// Admiral publish transitions. Absent on older peers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent_person_input: Option<bool>,
    /// The person has typed text into the session that no Enter has sent
    /// yet, or a key whose effect on the line skiffd cannot know.
    #[serde(default)]
    pub draft: bool,
    /// The session's turns, as the Host's skiffd counts them. All zero from
    /// a Host that does not count turns.
    #[serde(default)]
    pub turn: Turn,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub coordinator: bool,
    /// A project or fleet Skipper: its scope, a project's name or
    /// `fleet:<fleet>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_skipper: Option<String>,
    /// A project Skipper a fleet Skipper took over. It is a plain session
    /// until the Host's skiffd ends it at its next idle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retiring: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<WatchInfo>,
    /// The program's own OSC 7501 report. Absent from an older Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program_status: Option<ProgramStatus>,
    /// Why the session waits. Absent while it does not, or from an older Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_cause: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramStatus {
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stalled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ended: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ProgramChild>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramChild {
    pub id: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
}

fn is_false(b: &bool) -> bool {
    !b
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchOverdue {
    pub count: u64,
    /// Stable key of the latest escalation. Absent when the watcher sends its own alert.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overdue: Option<WatchOverdue>,
    pub since: u64,
    pub pids: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<WatchFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchFailure {
    pub kind: String,
    pub message: String,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Was {
    pub agent: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Away {
    pub path: String,
    pub command: String,
    pub at: u64,
}

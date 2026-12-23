use std::{path::PathBuf, time::Duration};

/// The pause before Enter. A TUI without bracketed paste guesses pastes
/// from fast input, and takes an Enter that comes too soon as a newline.
pub const ENTER_DELAY: Duration = Duration::from_millis(200);

use serde::{Deserialize, Serialize};

pub type SessionId = String;

/// Derived from the PTY stream and the foreground process only. Skiff
/// installs nothing into agent configs.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    /// New text arrived recently. A shell at its prompt is never working.
    Working,
    /// An agent shows its approval prompt, or another program rang the bell
    /// and has had no input since.
    Waiting,
    /// No new text for a while.
    Idle,
    /// The process exited.
    Done,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Agent,
    Task,
    Server,
    #[default]
    Shell,
}

/// What a client asks the daemon to start.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct SessionSpec {
    /// Display name. Empty means: use the command's file name.
    #[serde(default)]
    pub label: String,
    /// Initial session name. A user can replace this name later.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub role: Role,
    /// Working directory. `None` means the daemon's home directory.
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    /// Program to run. `None` or empty means the login shell.
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    /// Variables the program gets on top of the daemon's own, as a task
    /// type's instruction file for opencode. Not saved: a restore starts a
    /// shell. An older daemon drops them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<(String, String)>,
    /// A tool the app runs in its peek: not saved, not restored, not listed
    /// as a session. Runs the command as is, with no shell after it.
    #[serde(default)]
    pub peek: bool,
    /// The app run that opened this peek tool. See [`SessionInfo::peek_owner`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peek_owner: Option<String>,
    /// The Skiff agent's session. Never on the wire: only the daemon's
    /// guarded [`Request::Coordinator`] and a restore set it.
    ///
    /// [`Request::Coordinator`]: crate::protocol::Request::Coordinator
    #[serde(skip)]
    pub coordinator: bool,
    /// A project or fleet Skipper: its scope, a project's name or
    /// `fleet:<fleet>`. The CLI starts it with at most one live per scope.
    /// Saved: a restore marks the pane again, at most one per scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipper: Option<String>,
    #[serde(default = "default_cols")]
    pub cols: u16,
    #[serde(default = "default_rows")]
    pub rows: u16,
}

fn default_cols() -> u16 {
    120
}
fn default_rows() -> u16 {
    40
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    pub label: String,
    pub role: Role,
    pub cwd: PathBuf,
    pub command: String,
    /// Program in the PTY's foreground process group, when available.
    #[serde(default)]
    pub foreground_program: Option<String>,
    pub args: Vec<String>,
    pub state: SessionState,
    pub cols: u16,
    pub rows: u16,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    /// This terminal's own theme id; wins over the project's.
    #[serde(default)]
    pub theme: Option<String>,
    /// The name Skiff or the user gave. It wins over `title`.
    #[serde(default)]
    pub name: Option<String>,
    /// The terminal title the program set (OSC 0 or 2), if any.
    #[serde(default)]
    pub title: Option<String>,
    /// Unix ms. Defaulted so an older daemon still deserializes.
    #[serde(default)]
    pub started_at: u64,
    /// Unix ms of the last PTY read.
    #[serde(default)]
    pub last_output_at: u64,
    /// Total bytes read from this session's PTY. A reload keeps the count;
    /// a restored shell starts again at zero.
    #[serde(default)]
    pub output_bytes: u64,
    /// Other worktrees the session's processes ran in during the last minute.
    #[serde(default)]
    pub away: Vec<Away>,
    /// The last agent seen in front, kept across restores so the pane can offer
    /// to resume it.
    #[serde(default)]
    pub was: Option<Was>,
    /// `was` as a restore found it. The pane offers to resume it until an
    /// agent runs there again.
    #[serde(default)]
    pub resume: Option<Was>,
    /// An agent finished its turn, or a command finished in a shell, and no
    /// client has seen the pane since.
    #[serde(default)]
    pub unread: bool,
    /// The exit code of the last agent the launch wrapper ran here, until a
    /// client sees the pane or an agent runs there again.
    #[serde(default)]
    pub agent_exit: Option<i32>,
    /// The session's own shell is in front, at its prompt: no program runs
    /// in it, and no line typed into it runs yet. A program that has the
    /// shell's name is not the shell. `None` from a skiffd older than this
    /// field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_prompt: Option<bool>,
    /// Started for the app's peek. See [`SessionSpec::peek`].
    #[serde(default)]
    pub peek: bool,
    /// The app run that opened this peek tool. A session list leaves it out
    /// when that run has gone, so any app may clean the session up. A reload
    /// keeps it; a peek is never saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peek_owner: Option<String>,
    /// A peek tool took the terminal (raw input or the alternate screen): it
    /// is a terminal tool, and the app shows it.
    #[serde(default)]
    pub interactive: bool,
    /// Counts the input the session took. A [`Request::Submit`] names the
    /// count it read, and the daemon refuses it when input came after.
    ///
    /// [`Request::Submit`]: crate::protocol::Request::Submit
    #[serde(default)]
    pub input_gen: u64,
    /// The session's turns, as skiffd counts them. See [`Turn`].
    #[serde(default)]
    pub turn: Turn,
    /// Unix ms when skiffd last took keys from a person at a terminal (a
    /// write with origin `terminal`). `None` when no person typed since the
    /// session started. A program's write, a reply to a query and a focus
    /// or mouse report leave it. It changes no state and sends no update.
    /// Defaulted so a reload handover from protocol 27 still reads.
    #[serde(default)]
    pub last_person_input_at: Option<u64>,
    /// The person typed text into the session that no Enter sent yet, as
    /// skiffd reads it from their keys, whatever program is in front. A key
    /// whose effect on the line skiffd cannot know (an arrow, Tab, Ctrl+U, a
    /// paste) also counts, until the next Enter. Only a person's keys set
    /// it; an Enter, Ctrl+C or Backspaces down to an empty line clear it.
    #[serde(default)]
    pub draft: bool,
    /// The Skiff agent's session (Skipper). At most one live session per
    /// daemon has it. A restore keeps it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub coordinator: bool,
    /// A project or fleet Skipper: its scope. See [`SessionSpec::skipper`].
    /// A reload and a restore keep it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipper: Option<String>,
    /// A Skipper a fleet Skipper took over. Its mark is gone, and skiffd
    /// ends it at its next idle: a shell at once, an agent once its turn
    /// ends. A reload keeps it; a restore does not.
    /// See [`Request::Retire`](crate::protocol::Request::Retire).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retiring: bool,
    /// The `skiff watch` processes registered for this session. `None` when
    /// none is, or from a daemon older than protocol 27. Not saved, not
    /// restored, not in a reload handover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<WatchInfo>,
    /// What the program in front last reported about itself with OSC 7501
    /// (Program Status Protocol): its root record. While it is set, it
    /// decides `state`. `None` when the program reports nothing, or from a
    /// daemon older than this field. A reload keeps it; a restore does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program_status: Option<ProgramStatus>,
    /// Why the session went to `waiting`, while it waits: "bell" (the
    /// program rang the bell), "prompt" (a prompt that asks for an answer is
    /// on screen), "title" (the window title says the program needs an
    /// action) or "report" (an OSC 7501 `blocked` report). A string, so a
    /// client reads a cause a newer daemon adds. `None` when the session does
    /// not wait, or from a daemon older than this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_cause: Option<String>,
    /// The session's message queue, while it holds messages: how many, and
    /// why the line waits. The messages come with [`Request::Queue`].
    /// `None`: no message waits, or a daemon without `queue@1`.
    ///
    /// [`Request::Queue`]: crate::protocol::Request::Queue
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<QueueInfo>,
}

/// A session's message queue in short. See [`SessionInfo::queue`].
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct QueueInfo {
    pub count: u32,
    /// Why the next message does not go when the turn ends. `None`: it goes
    /// when the open turn ends with `done`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<String>,
}

/// One message in a session's queue: text that `skiff send` held because a
/// turn was open. skiffd sends the first one when a turn ends with `done`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Queued {
    /// Its number in this daemon's queue file. It does not change.
    pub id: u64,
    pub text: String,
    /// Unix ms.
    pub added_at: u64,
    /// The session that added it (`SKIFF_SESSION`). `None`: a person's shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The program in front when it was added. It goes only to that program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The name that program reported for itself (OSC 7501 `app`) then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// "queued", "sending" (a delivery runs) or "not confirmed" (a delivery
    /// typed and could not confirm it: only a person removes or sends it).
    pub state: String,
}

/// What a client does with a session's queue. See [`Request::Queue`].
///
/// [`Request::Queue`]: crate::protocol::Request::Queue
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum QueueOp {
    /// Adds a message at the end. Only for a program that reports its state.
    Add {
        text: String,
        #[serde(default)]
        by: Option<String>,
    },
    List,
    /// Removes message `id`.
    Rm { id: u64 },
    Clear,
    /// Sends the first message now, with every check of `skiff send`. The
    /// reply comes when the delivery ended, with its exit code.
    Next,
}

/// A session's turns. skiffd alone opens, closes and counts them, so a
/// client reads a turn's end from `seq` and never from a change of state.
///
/// A turn opens when the program starts to work: its report says `working`
/// (OSC 7501), or, with no report, its state goes to working. Work a program
/// reports after a `done` or `error` with no input since is background work
/// (a shell it left running): it opens no turn.
///
/// A turn closes when the program stops: its report goes to `done`, `error`
/// or `idle`; with no report, its output goes quiet, or its shell's prompt
/// comes back. `blocked` keeps the turn open. Not every close counts: the
/// program's own startup work and a prompt turned down end no turn.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Turn {
    /// How many turns ended since the session's program started. It only
    /// goes up. A reload keeps it; a restore starts a new program at 0.
    #[serde(default)]
    pub seq: u64,
    /// A turn is open now. `skiff send` does not type into an open turn.
    #[serde(default)]
    pub open: bool,
    /// How turn `seq` ended: "done" or "error" (the program said so, or a
    /// shell's command ended), "stopped" (its report went back to idle: the
    /// person interrupted it, or the program never says done) or "quiet"
    /// (no report, and its output stopped). `None` while `seq` is 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    /// Unix ms when the open turn began, or the last one if none is open. 0: none yet.
    #[serde(default)]
    pub started_at: u64,
    /// Unix ms when turn `seq` ended. 0 while `seq` is 0.
    #[serde(default)]
    pub ended_at: u64,
}

/// What a [`Request::Submit`](crate::protocol::Request::Submit) requires of
/// the session before it types. skiffd checks it with `input_gen`, under
/// one lock, so the state cannot change between the check and the keys.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    /// Only that the session lives and took no input since the check.
    None,
    /// No prompt waits for the person. For the Enter after a confirmed
    /// paste: the paste's own echo may read as work.
    NoPrompt,
    /// No prompt waits and no turn is open: the session can take a task.
    Ready,
}

/// Why a submit typed nothing.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "why")]
pub enum Refusal {
    /// The session took input after the caller read `input_gen`.
    Input,
    /// It waits for the person, with [`SessionInfo::waiting_cause`].
    Waiting { cause: Option<String> },
    /// A turn is open.
    Working,
    /// Its program exited.
    Done,
}

impl SessionInfo {
    /// Why a submit with `gate` must not type into this session now, by
    /// its state alone. The one rule: skiffd applies it at the submit, and
    /// `skiff send` reads it first to say why without typing.
    ///
    /// A turn is open or it is not ([`Turn::open`]): work a program reports
    /// after its turn ended (a shell it left running) refuses nothing.
    pub fn refuses(&self, gate: Gate) -> Option<Refusal> {
        if self.state == SessionState::Done {
            return Some(Refusal::Done);
        }
        if gate == Gate::None {
            return None;
        }
        if self.state == SessionState::Waiting {
            return Some(Refusal::Waiting { cause: self.waiting_cause.clone() });
        }
        (gate == Gate::Ready && self.turn.open).then_some(Refusal::Working)
    }
}

/// A program's own report of its state, from OSC 7501. Strings, not enums,
/// so a client reads a value a newer daemon adds.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ProgramStatus {
    /// "idle", "working", "blocked", "done" or "error". `state` shows
    /// "blocked" as waiting, and "done" and "error" as idle.
    pub state: String,
    /// What a "blocked" program waits for: "permission", "question" or "auth".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The program's message, decoded, as plain text with no control characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
    /// The program's title for the task, decoded and cleaned like `msg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Percent done, 0 to 100, while working or blocked. `None`: no figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// The program's name for itself, such as "codex" or "claude-code".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// "working", with no output for a long while: the program may hang.
    /// A hint only; the state stays working.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stalled: bool,
    /// The program left: it exited, its shell's prompt came back, or another
    /// program came in front. Only a "done" or "error" is kept so, until the
    /// pane is seen or new work starts; it no longer decides `state`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ended: bool,
    /// The program's records under its own, such as its sessions or
    /// subagents, by id. Empty when it reports none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ProgramChild>,
}

/// A record a program reports under its own with an `id`: a session or a
/// subagent of it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ProgramChild {
    /// Its path, such as "s1" or "s1/a2".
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

/// The watchers registered for a session with [`Request::Watching`].
///
/// [`Request::Watching`]: crate::protocol::Request::Watching
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WatchInfo {
    /// Unix ms of the oldest live registration.
    pub since: u64,
    /// Watcher pids, from the connection's peer credentials.
    pub pids: Vec<u32>,
    /// The newest failure any registered watcher reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<WatchFailure>,
    /// The live panes the watchers follow: those with an open ledger task,
    /// sorted. `None` when no watcher reports it (one older than this field,
    /// or one that has not read the ledger yet): unknown, not nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<Vec<SessionId>>,
}

/// A watcher's last line did not reach the agent, or it cannot read the ledger.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WatchFailure {
    /// "undelivered": a line was typed and no turn started.
    /// "ledger": the ledger could not be read 3 steps in a row.
    /// "held": lines wait for the agent for a minute or more; the message says why.
    pub kind: String,
    /// The watch log line, for the tooltip.
    pub message: String,
    /// Unix ms.
    pub at: u64,
}

impl SessionInfo {
    /// The pane's process generation: its start time. A reload keeps the
    /// session and its program, so it keeps the generation. A restore or a
    /// new start runs a new program under the old id, so the generation
    /// changes. `None` from a daemon too old to send a start time.
    pub fn generation(&self) -> Option<u64> {
        (self.started_at != 0).then_some(self.started_at)
    }
}

/// An agent that ran in a session, and the last title it set.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Was {
    /// The agent kind, as the foreground watcher names it: "claude", "codex"...
    pub agent: String,
    #[serde(default)]
    pub title: Option<String>,
}

/// A worktree other than the session's own, where one of its processes ran.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Away {
    /// The worktree root: the deepest folder with a `.git` entry.
    pub path: PathBuf,
    /// The name of the last process seen there.
    pub command: String,
    /// Unix ms of the last time a process was seen there.
    pub at: u64,
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

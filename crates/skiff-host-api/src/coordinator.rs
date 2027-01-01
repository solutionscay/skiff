//! M6 data plane: Skipper's ledger as the Ledger panel reads it (`ledger@1`),
//! Skipper's settings and task types (`skipper@1`), their changes and the
//! folder change (`skipper_config@1`), the instruction files
//! (`skipper_file@1`), and Skipper's session and watcher on the Host
//! (`skipper_run@1`). Served by `skiff-host` from the Host's own
//! `ledger.db` and config: `skiff ledger` on the Host stays the ledger's only
//! writer. A result is read by its row's
//! uid, never by a path the client names, and comes back as bounded bytes or
//! text. Paths here are the Host's, for display only.
use serde::{Deserialize, Serialize};

/// One ledger row as the panel takes it: a task, or a plan with the state
/// its tasks give it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostLedgerRow {
    pub id: i64,
    /// 8 hex characters; names the row in `ledger_result`.
    pub uid: String,
    /// `task`; `plan`: a row with no pane that groups tasks; or `handoff`:
    /// a Skipper's task for a project Skipper, with its tasks under it.
    pub kind: String,
    /// The coordinator whose row it is: `grand`, or a project Skipper's project.
    #[serde(default = "grand")]
    pub owner: String,
    /// The plan's or the hand-off's uid.
    #[serde(default)]
    pub parent: Option<String>,
    /// The full session id on the Host's skiffd. A plan has none.
    #[serde(default)]
    pub pane_id: Option<String>,
    /// The pane's generation at the send.
    #[serde(default)]
    pub pane_gen: Option<i64>,
    /// Empty: no project.
    pub project: String,
    pub task: String,
    pub sent_at: String,
    #[serde(default)]
    pub title: Option<String>,
    /// `sent`, `pending`, `blocked` or `done`. A plan's comes from its tasks.
    pub state: String,
    pub updated_at: String,
    /// The task type from `[skiff_agent.tasks]`.
    #[serde(default, rename = "type")]
    pub task_type: Option<String>,
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    #[serde(default)]
    pub reported_at: Option<String>,
    /// When the person, or Skiff once every task was done, and reported or
    /// flushed,
    /// closed the work. Only a work head has it.
    #[serde(default)]
    pub closed_at: Option<String>,
    /// The work's bucket, as `skiff ledger ls` on the Host gives it:
    /// `working`, `open` or `finished`. Every row of one work has the same one.
    /// Empty from a Host that predates it: a `ledger@1` reply without it
    /// stays readable.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bucket: String,
    /// When skiff set the task done because its pane was gone.
    #[serde(default)]
    pub gone_at: Option<String>,
    /// The pane is on another skiffd than the Host's: it was not checked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
    /// The Host can serve the row's result (`ledger_result`): a regular
    /// file inside the ledger's folder, reached without a link.
    pub result_exists: bool,
    /// When Settings › Disk use flushed the row's work folder. Absent from a
    /// Host that predates it: a `ledger@1` reply without it stays readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flushed_at: Option<String>,
    /// How a done task ended: `succeeded`, `failed`, `interrupted` or
    /// `unobserved`. Absent from an older Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// A schedule's run: the schedule's uid (`schedules@2`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// The commit the task names as its evidence (`--expect commit`).
    /// Absent from an older Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_ref: Option<String>,
    /// How many times the ledger sent the task's text into a pane: its
    /// `deliveries` rows of kind `send`. Absent from an older Host, and on a
    /// row with no send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends: Option<u32>,
    /// In a `session_log@1` reply: each change of the row's state that the
    /// Host's event log keeps, oldest first. Empty from an older Host, and
    /// for a row with no change in the log.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<TaskChange>,
}

/// One change of a ledger row's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskChange {
    /// Unix ms.
    pub at: u64,
    /// The state from then on: `pending`, `sent`, `blocked` or `done`.
    pub state: String,
}

/// One schedule as the Ledger's Schedules tab and Settings › Schedules show
/// it (`schedules@2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostSchedule {
    pub uid: String,
    pub name: String,
    pub cron: String,
    /// The When sentence in words.
    pub when: String,
    /// No sentence shows the cron: it shows after the words.
    #[serde(default)]
    pub custom: bool,
    /// Start the next iteration after the current run closes.
    #[serde(default)]
    pub continuous: bool,
    #[serde(default)]
    pub max_runs: Option<i64>,
    /// Command the scheduler runs on this Host to check the goal.
    #[serde(default)]
    pub goal_check: Option<String>,
    /// Runs started across the series, including those outside `runs`.
    #[serde(default)]
    pub run_count: i64,
    /// `goal`, `limit`, `failures` or `error`.
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub last_check: Option<String>,
    /// Admiral hears of each run. `false`: only of a run that did not
    /// succeed. A Host from before the setting reports each run.
    #[serde(default = "yes")]
    pub report: bool,
    #[serde(default)]
    pub command: Option<String>,
    /// Seconds. Absent: 600.
    #[serde(default)]
    pub timeout: Option<i64>,
    /// `always`, `on-fail` or `on-output`.
    #[serde(default)]
    pub gate: Option<String>,
    /// `type`, `pane` or `skipper`. Absent: command only.
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default, rename = "type")]
    pub task_type: Option<String>,
    #[serde(default)]
    pub pane: Option<String>,
    /// `grand` or a project, for a Skipper target.
    #[serde(default)]
    pub owner: Option<String>,
    /// The prompt file in the Host's Skipper folder, for display:
    /// `schedules/<uid>.md`.
    #[serde(default)]
    pub prompt_file: String,
    /// The prompt's size in bytes. Absent: none (missing, empty, or its
    /// `# <name>` line alone).
    #[serde(default)]
    pub prompt: Option<u64>,
    #[serde(default)]
    pub paused_at: Option<String>,
    /// The next run in the Host's local time. Absent while paused or stopped.
    #[serde(default)]
    pub next: Option<String>,
    /// The next run in UTC, `2026-11-11T01:30:00Z`, for the app to show in
    /// its own time zone. Absent while paused or stopped, and from an older Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<String>,
    /// `succeeded`, `failed`, `running`, `pending` or `skipped`. Absent: no run yet.
    #[serde(default)]
    pub last: Option<String>,
    /// A run is open: Run now is off.
    #[serde(default)]
    pub open: bool,
    /// The newest runs, newest first.
    #[serde(default)]
    pub runs: Vec<HostScheduleRun>,
}

/// A run: an ordinary ledger row, its status, and the agent step under it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostScheduleRun {
    pub row: HostLedgerRow,
    /// `pending`, `running`, `failed` or `succeeded`.
    pub status: String,
    /// The start in the Host's local time.
    pub at: String,
    #[serde(default)]
    pub kids: Vec<HostLedgerRow>,
}

/// A cron line checked on the Host: its next runs in local time, or the one
/// error line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostCronPreview {
    #[serde(default)]
    pub next: Vec<String>,
    /// The same runs in UTC, for the app to show in its own time zone.
    /// Empty from an older Host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_at: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
    pub when: String,
    #[serde(default)]
    pub custom: bool,
}

fn yes() -> bool {
    true
}

fn grand() -> String {
    "grand".into()
}

/// A task type: Skipper starts a task of this type with this agent and model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTaskType {
    #[serde(rename = "type")]
    pub name: String,
    pub agent: String,
    #[serde(default)]
    pub model: Option<String>,
    /// Saved value if the preview omits or normalizes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_model: Option<String>,
    /// The type's instruction file on the Host, there or not:
    /// `types/<type>.md` in its Skipper folder. Empty from an older Host.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// The file's size in bytes. Absent: none (missing, empty, or its
    /// `# <type>` line alone), or an older Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<u64>,
    /// The command line the Host's skiffd builds. `None` when the agent is
    /// gone, or when it cannot take the file.
    #[serde(default)]
    pub command: Option<String>,
    /// Why the row does not start what it says.
    #[serde(default)]
    pub error: Option<String>,
}

/// `[skiff_agent]` as the Host reads it, with the folder's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSkipper {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub skipper_name: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    /// The Skipper's model. Absent: the agent's default.
    #[serde(default)]
    pub model: Option<String>,
    /// The Host's Skipper folder. Absent when the override is refused.
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub folder_error: Option<String>,
    /// The folder the Host's config names, refused or not.
    pub configured: String,
    /// `ready`, `missing` (the Host could not make it), `other` or `refused`.
    pub folder_status: String,
    pub continue_on_restore: bool,
    /// The agent project and fleet Skippers start. Absent: the Skipper's.
    #[serde(default)]
    pub project_agent: Option<String>,
    /// Their model. Absent: the agent's default.
    #[serde(default)]
    pub project_model: Option<String>,
    /// The Skippers list's order, by scope. Empty: tree order, also from an
    /// older Host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skippers_order: Vec<String>,
    /// One project or fleet Skipper's own agent and model, by scope: a
    /// project's name or `fleet:<name>`. A Skipper with no row starts
    /// `project_agent`. Empty: none, also from an older Host.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub skippers: std::collections::BTreeMap<String, SkipperAgent>,
    /// `[skiff_agent.tasks]` in file order.
    pub tasks: Vec<HostTaskType>,
    /// The folder of the task types' files, as `~/…/types/`. Empty from an
    /// older Host.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub types: String,
    /// Each Skipper's instruction file, in tree order: `AGENTS.md`, then
    /// each fleet's and each open project's `SKIPPER.md`.
    #[serde(default)]
    pub instructions: Vec<HostInstruction>,
}

/// An instruction file on the Host, by what it is for, never by a path the
/// client names (`skipper_file@1`). The Host makes the path in its Skipper
/// folder: `AGENTS.md`, `fleets/<fleet>/SKIPPER.md`,
/// `projects/<project>/SKIPPER.md` or `types/<type>.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum HostFileScope {
    /// `AGENTS.md`: the Skipper's, and the base of every Skipper.
    Skipper,
    Fleet(String),
    Project(String),
    /// A task type's instructions.
    Type(String),
    /// A schedule's prompt, by the schedule's uid (`schedules@2`).
    Schedule(String),
}

/// One row of Settings › Skippers › Instructions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInstruction {
    pub scope: HostFileScope,
    /// Its path in the Host's Skipper folder, for display.
    pub file: String,
    /// `none`, `template`, `edited` or `edited-template-changed`.
    pub status: String,
    /// Unix time in milliseconds. Absent with no file.
    #[serde(default)]
    pub modified: Option<u64>,
    /// In bytes. Absent with no file.
    #[serde(default)]
    pub size: Option<u64>,
}

/// An instruction file's text as the Host read it, and its revision: a
/// write made from another revision is refused (`conflict`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSkipperFile {
    pub text: String,
    pub revision: String,
}

/// One change to the Host's `[skiff_agent]` (`skipper_config@1`), in the
/// JSON Settings sends: `{ "key": …, "value": … }`. `None` or empty takes
/// the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "key", content = "value", rename_all = "snake_case")]
pub enum SkipperEdit {
    Name(Option<String>),
    SkipperName(Option<String>),
    Agent(Option<String>),
    /// One word. `None`: the agent's default.
    Model(Option<String>),
    ContinueOnRestore(bool),
    /// `None`: Same as Skipper.
    ProjectAgent(Option<String>),
    ProjectModel(Option<String>),
    /// The Skippers list's order, by scope. Empty: tree order.
    SkippersOrder(Vec<String>),
    /// One project or fleet Skipper's own agent. No agent: the row goes.
    Skipper(SkipperAgentEdit),
    /// A new row at the end of Task types.
    AddTask(TaskEdit),
    /// A row's agent or model.
    Task(TaskEdit),
    RenameTask { from: String, to: String },
    RemoveTask(String),
    /// Remove only the confirmed row. Older Hosts reject this edit.
    RemoveTaskChecked(TaskEdit),
}

/// A project or fleet Skipper's own agent and model. Absent model: the
/// agent's default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipperAgent {
    pub agent: String,
    #[serde(default)]
    pub model: Option<String>,
}

/// One Skipper row's change, by scope. No agent: the Skipper follows
/// `project_agent` again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipperAgentEdit {
    pub scope: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

/// A task type row. An empty or absent model is the agent's default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskEdit {
    #[serde(rename = "type")]
    pub name: String,
    pub agent: String,
    #[serde(default)]
    pub model: Option<String>,
}

/// What a move of the agent's folder did (`skipper_config@2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipperFolderMoved {
    pub from: String,
    pub to: String,
    /// A step after the move that did not work. The move stands.
    #[serde(default)]
    pub warning: Option<String>,
}

/// One project Skipper that a fleet Skipper's takeover stops, as the
/// confirm names it (`skipper_run@2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakenSkipper {
    pub project: String,
    /// The project Skipper's session id.
    pub session: String,
    /// Its open tasks: sent, pending or blocked.
    pub tasks: Vec<TakenTask>,
    /// The uids of the open hand-offs it holds.
    pub handoffs: Vec<String>,
}

/// An open task a takeover moves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakenTask {
    pub uid: String,
    pub title: String,
}

/// Skipper's session on the Host, found or started (`skipper_run@1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipperOpened {
    pub session: crate::InventorySession,
    pub created: bool,
    /// The Host typed the agent or its continue line into a bare shell.
    pub typed: bool,
    /// Why the Host's watcher did not start for it.
    #[serde(default)]
    pub watch_error: Option<String>,
}

//! Settings › Disk use's Host stores (`disk_use@1`), and Settings ›
//! Skippers' cleanup (`skipper_cleanup@1`) (#307).

use serde::{Deserialize, Serialize};

/// One store that skiffd writes on the Host: its size on disk, how many
/// rows or events it holds, and how many days it keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostStore {
    /// The file with its `-wal`, `-shm` and journal files.
    pub bytes: u64,
    /// `None`: the file could not be read now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// The event log's reserve file. 0 for a store with none.
    #[serde(default)]
    pub reserve: u64,
    /// `0`: all stay.
    pub days: u32,
}

/// The Host's session log and event log. `None`: no file on the Host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct HostDiskStores {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_log: Option<HostStore>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_log: Option<HostStore>,
}

/// One project or fleet Skipper with a setup on the Host: an instruction
/// file, or its own `[skiff_agent.skippers]` row. A Skipper with neither
/// never started and has no row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSkipperRow {
    /// A project's name, or `fleet:<name>`.
    pub scope: String,
    /// `open`, `closed`: its project or fleet is closed, or `gone`: it is
    /// not in the Host's projects, and its folder is still there.
    pub project: String,
    /// The state of its instruction file: `none`, `template` or `edited`.
    pub status: String,
    /// Its file in the agent folder, `projects/<name>/SKIPPER.md`.
    pub file: String,
    /// A session of the Skipper runs on the Host.
    pub running: bool,
    /// It has ledger work that is not closed: its own, or a hand-off to it.
    pub open_work: bool,
    /// When it was last used, Unix ms: its newest ledger row or session.
    /// `None`: neither is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<u64>,
}

/// What a Remove did to one scope. `error`: why it was refused or failed;
/// nothing of that scope was removed then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipperRemoved {
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

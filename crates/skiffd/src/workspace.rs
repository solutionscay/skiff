//! Groups and sessions saved to disk, so a daemon restart or a reboot brings
//! back the layout and the names. Processes do not survive: each session comes
//! back as a shell in its folder, under its old id.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use skiff_core::{
    group::Group,
    session::{Role, SessionId, SessionInfo, Was},
};

#[derive(Serialize, Deserialize, Default)]
pub struct Workspace {
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub sessions: Vec<SavedSession>,
}

/// What a session needs to come back. `command` and `args` are what ran, kept
/// for resuming the agent later; a restore starts a shell for now.
#[derive(Serialize, Deserialize, Clone)]
pub struct SavedSession {
    pub id: SessionId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub role: Role,
    pub cwd: PathBuf,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub theme: Option<String>,
    /// The last agent seen in the pane, shown after a restore.
    #[serde(default)]
    pub was: Option<Was>,
    /// The exit code of the last agent, when no client has seen it yet.
    #[serde(default)]
    pub agent_exit: Option<i32>,
    pub cols: u16,
    pub rows: u16,
    /// The Skiff agent's session.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub coordinator: bool,
    /// A project or fleet Skipper: its scope. A restore marks the pane
    /// again, so its ledger writes and its watcher keep working.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipper: Option<String>,
    /// A Skipper a fleet Skipper took over, due to end at its next idle. A
    /// restore drops it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retiring: bool,
}

impl From<&SessionInfo> for SavedSession {
    fn from(info: &SessionInfo) -> Self {
        Self {
            id: info.id.clone(),
            name: info.name.clone(),
            label: info.label.clone(),
            role: info.role,
            cwd: info.cwd.clone(),
            command: info.command.clone(),
            args: info.args.clone(),
            theme: info.theme.clone(),
            was: info.was.clone(),
            agent_exit: info.agent_exit,
            cols: info.cols,
            rows: info.rows,
            coordinator: info.coordinator,
            skipper: info.skipper.clone(),
            retiring: info.retiring,
        }
    }
}

/// `SKIFF_STATE` overrides. A socket with private state (see
/// [`skiff_core::state`]) keeps it there. Otherwise
/// `<state dir>/skiff/workspace.json`, the same in every build.
pub fn path() -> PathBuf {
    skiff_core::state::workspace_path()
}

/// A missing file is an empty workspace, not an error. Only the read says it
/// is missing: `exists` also says no when it cannot look.
pub fn load(file: &Path) -> Result<Workspace> {
    let text = match std::fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Workspace::default()),
        read => read.with_context(|| format!("read {}", file.display()))?,
    };
    serde_json::from_str(&text).with_context(|| format!("parse {}", file.display()))
}

pub fn save(file: &Path, ws: &Workspace) -> Result<()> {
    // The disk test accepts this connection while the saver owns the write.
    // Closing it releases the saver, including when the test unwinds.
    #[cfg(debug_assertions)]
    if let Some(socket) = std::env::var_os("SKIFF_TEST_PAUSE_SAVE") {
        if let Ok(mut pause) = std::os::unix::net::UnixStream::connect(socket) {
            use std::io::Read;
            pause.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
            let _ = pause.read(&mut [0])?;
        }
    }
    skiff_core::config::write_atomic(file, &serde_json::to_string_pretty(ws)?)
}

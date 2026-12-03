//! Whose state a process uses: the person's, or a private copy for its
//! socket. Only the default socket, `<runtime dir>/skiff/skiffd.sock` in
//! every build, serves the person's `projects.toml`, workspace, Skiff agent
//! folder and ledger. Any other socket (a `SKIFF_SOCKET` override) gets a
//! folder of its own next to the socket, so a test daemon never reads or
//! writes live state.
//! `SKIFF_REAL_STATE=1` opts a process on another socket in. `SKIFF_CONFIG`,
//! `SKIFF_STATE` and `SKIFF_LEDGER` still name a file each.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Set to `1` to use the person's state from another socket.
pub const REAL_ENV: &str = "SKIFF_REAL_STATE";

static SOCKET: OnceLock<PathBuf> = OnceLock::new();

/// The socket this process serves or talks to, when it is not the computed
/// one: the daemon's bound socket, or the CLI's `--socket`. The first call wins.
pub fn set_socket(path: PathBuf) {
    let _ = SOCKET.set(path);
}

/// The socket the state follows.
pub fn socket() -> PathBuf {
    SOCKET.get().cloned().unwrap_or_else(crate::socket::socket_path)
}

/// The socket the app and its daemon use: the default of every build, with
/// no `SKIFF_SOCKET`.
pub fn live_socket() -> PathBuf {
    crate::socket::runtime_dir().join("skiff").join(crate::socket::SOCKET_NAME)
}

/// `socket` is the live socket.
pub fn is_live(socket: &Path) -> bool {
    same_socket(socket, &live_socket())
}

/// Two socket paths name the same file. The folders are compared with links
/// resolved, as a socket may not exist yet.
pub fn same_socket(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| match (p.parent().and_then(|d| d.canonicalize().ok()), p.file_name()) {
        (Some(d), Some(f)) => d.join(f),
        _ => p.to_path_buf(),
    };
    a == b || norm(a) == norm(b)
}

/// The private state folder of `socket`: `x.sock` keeps it in `x.state`.
pub fn dir_for(socket: &Path) -> PathBuf {
    socket.with_extension("state")
}

/// `None`: this process uses the person's state. Else the private folder
/// that holds `config/projects.toml`, `workspace.json` and `skiff-agent/`.
pub fn private_dir() -> Option<PathBuf> {
    if std::env::var(REAL_ENV).is_ok_and(|v| v == "1") {
        return None;
    }
    let s = socket();
    (!is_live(&s)).then(|| dir_for(&s))
}

/// skiffd's workspace file. `SKIFF_STATE` overrides. A socket with private
/// state keeps it there. Otherwise `<state dir>/skiff/workspace.json`, the
/// same in every build.
pub fn workspace_path() -> PathBuf {
    if let Ok(p) = std::env::var("SKIFF_STATE") {
        return PathBuf::from(p);
    }
    if let Some(d) = private_dir() {
        return d.join("workspace.json");
    }
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("skiff")
        .join("workspace.json")
}

/// Under this much free space, the disk that holds a state file is `low`.
pub const LOW_BYTES: u64 = 32 * 1024 * 1024;

/// The bytes this account can still write on the disk that holds `path`: an
/// existing file or folder. `None` when the system does not say.
#[cfg(unix)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c` is a NUL-terminated path, and `st` is a zeroed struct
    // that statvfs fills.
    let st = unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(c.as_ptr(), &mut st) == 0).then_some(st)
    }?;
    #[allow(clippy::unnecessary_cast)]
    Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

/// The session state log's name, beside the workspace file.
pub const SESSION_LOG: &str = "session-log.db";

/// The session state log beside the workspace file `workspace`.
pub fn session_log_beside(workspace: &Path) -> PathBuf {
    workspace.parent().map_or_else(|| PathBuf::from(SESSION_LOG), |d| d.join(SESSION_LOG))
}

pub const EVENTS: &str = "events.db";

/// The event log beside the workspace file `workspace`.
pub fn events_beside(workspace: &Path) -> PathBuf {
    workspace.parent().map_or_else(|| PathBuf::from(EVENTS), |d| d.join(EVENTS))
}

/// The event log of this process's daemon. Only skiffd opens it.
pub fn events_path() -> PathBuf {
    events_beside(&workspace_path())
}

/// The session state log of this process's daemon: skiffd writes it,
/// skiff-host and Settings › Disk use read it.
pub fn session_log_path() -> PathBuf {
    session_log_beside(&workspace_path())
}

/// The person's `projects.toml`, whatever this process uses.
pub fn real_config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("skiff").join("projects.toml")
}

/// The Skiff agent folder of the person's state: the `[skiff_agent] folder`
/// in their `projects.toml`, and `~/skiff-agent`. A process on another
/// socket must not run a Skiff agent in either.
pub fn real_agent_folders() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dirs::home_dir().map(|h| h.join("skiff-agent")).into_iter().collect();
    if let Some(f) = crate::config::load_from(&real_config_path()).ok().and_then(|c| c.skiff_agent.folder) {
        out.push(f);
    }
    out
}

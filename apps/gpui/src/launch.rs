//! How the client finds its daemon.
//!
//! - `--live`: live mode. The client attaches to the default socket, the one
//!   the desktop app uses, and ignores any `SKIFF_SOCKET` it inherits. It
//!   shares its settings and sessions without starting a daemon.
//! - `SKIFF_SOCKET` set: test mode. The client attaches to that private
//!   socket without starting skiffd.
//! - Installed Linux and macOS packages share the desktop daemon and start
//!   the bundled skiffd if the default socket has no listener.
//! - Unpackaged builds: The client uses a private socket in
//!   `<state dir>/skiff-gpui/` and starts `skiffd` from its own folder when
//!   that socket does not answer. The daemon runs with the person's HOME and
//!   login PATH, so agents find their own programs and sign-in. Its state,
//!   `projects.toml` included, stays beside the socket. The watcher is off.
//!   The daemon outlives the window, so the sessions do too.
//!
//! After skiffd answers, all modes share or start skiff-host beside it.
//!
//! In private mode the person's own Skiff files are only read: their `projects.toml` lists
//! projects to add, and its `[agents]` table is mirrored into the private
//! file so custom agents and enabled agents match.
use std::{
    os::unix::{fs::DirBuilderExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use skiff_core::state;

/// Whose daemon the client uses.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The private daemon that this client starts.
    Private,
    /// A private test socket from `SKIFF_SOCKET`.
    Test,
    /// The running Skiff daemon, shared with the desktop app.
    Live,
}

/// The environment that points a process at other Skiff state. Live mode
/// drops it, so the client and `skiff-core` read the person's own files.
const OVERRIDES: &[&str] = &[
    "SKIFF_SOCKET",
    state::REAL_ENV,
    "SKIFF_CONFIG",
    "SKIFF_STATE",
    "SKIFF_LEDGER",
];

pub struct Launch {
    pub socket: PathBuf,
    /// The person's `projects.toml`: for the private Add project list.
    pub inventory: PathBuf,
    /// The person's `client.toml`: for the app theme.
    pub client_toml: PathBuf,
    /// The daemon this run started, if any.
    pub started: Option<u32>,
    pub mode: Mode,
}

/// Call first in `main`, before any thread starts. This can change the environment.
pub fn prepare() -> Result<Launch> {
    if std::env::args().skip(1).any(|a| a == "--live") {
        return live(false);
    }
    let test_socket = std::env::var_os("SKIFF_SOCKET").is_some();
    if !test_socket {
        let exe = std::env::current_exe()?;
        if exe.ends_with("lib/skiff-gpui/skiff-gpui") || exe.ends_with("Contents/MacOS/skiff-gpui")
        {
            return live(true);
        }
    }
    let real = state::real_config_path();
    let client_toml = real.with_file_name("client.toml");
    if test_socket {
        let socket = skiff_core::socket::socket_path();
        ensure!(
            state::private_dir().is_some() && !state::is_live(&socket),
            "Set SKIFF_SOCKET to a private skiffd socket"
        );
        return Ok(Launch {
            socket,
            inventory: real,
            client_toml,
            started: None,
            mode: Mode::Test,
        });
    }
    ensure!(
        std::env::var(state::REAL_ENV).as_deref() != Ok("1"),
        "skiff-gpui does not use the state of the running Skiff"
    );
    let dir = dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .context("no state folder")?
        .join("skiff-gpui");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let socket = dir.join("skiffd.sock");
    ensure!(!state::is_live(&socket), "refusing the live Skiff socket");
    // A Unix socket path has a size limit of about 100 bytes.
    ensure!(
        socket.as_os_str().len() < 100,
        "{} is too long for a socket. Set XDG_STATE_HOME to a shorter folder",
        socket.display()
    );
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("SKIFF_SOCKET", &socket) };
    let private = state::private_dir().context("the socket has no private state")?;
    if let Err(e) = mirror_agents(&real, &private.join("config").join("projects.toml")) {
        eprintln!("skiff-gpui: agent list not mirrored: {e:#}");
    }
    let started = if UnixStream::connect(&socket).is_ok() {
        None
    } else {
        Some(start_daemon(&dir, &socket, true)?)
    };
    Ok(Launch {
        socket,
        inventory: real,
        client_toml,
        started,
        mode: Mode::Private,
    })
}

/// Only the package default may start skiffd. Explicit --live only attaches.
fn live(bootstrap: bool) -> Result<Launch> {
    for name in OVERRIDES {
        // SAFETY: no other thread runs yet.
        unsafe { std::env::remove_var(name) };
    }
    let socket = state::live_socket();
    ensure!(
        state::private_dir().is_none(),
        "{} is not the default Skiff socket",
        socket.display()
    );
    use std::io::ErrorKind::{ConnectionRefused, NotFound};
    let started = match UnixStream::connect(&socket) {
        Ok(_) => None,
        Err(e) if bootstrap && matches!(e.kind(), NotFound | ConnectionRefused) => {
            Some(start_shared(&socket)?)
        }
        Err(e) => bail!(
            "No Skiff daemon answers at {} ({e}). Open Skiff, then try again",
            socket.display()
        ),
    };
    let real = state::real_config_path();
    Ok(Launch {
        socket,
        client_toml: real.with_file_name("client.toml"),
        inventory: real,
        started,
        mode: Mode::Live,
    })
}

// The launcher clears APPIMAGE. Identify the mounted layout by AppRun.
#[cfg(target_os = "linux")]
pub(crate) fn is_appimage(exe: &Path) -> bool {
    exe.ancestors().nth(3).is_some_and(|prefix| {
        prefix.ends_with("usr")
            && prefix.parent().is_some_and(|root| {
                std::fs::read_link(root.join("AppRun"))
                    .is_ok_and(|link| link == Path::new("usr/bin/skiff-gpui"))
            })
    })
}

/// Match the desktop launch environment. Only skiffd may reclaim a stale socket.
fn start_shared(socket: &Path) -> Result<u32> {
    let exe = std::env::current_exe()?;
    let daemon = exe.with_file_name("skiffd");
    #[cfg(target_os = "linux")]
    let daemon = if is_appimage(&exe) {
        // The mount disappears on quit. skiffd starts its sibling CLI for the watcher.
        let bin = dirs::data_dir()
            .context("no data folder")?
            .join("skiff-gpui/bin");
        crate::local_host::copy_out(&exe.with_file_name("skiff"), &bin)?;
        crate::local_host::copy_out(&daemon, &bin)?
    } else {
        daemon
    };
    skiff_core::socket::prepare_socket_dir(socket)?;
    let log = socket.with_extension("log");
    let _ = std::fs::rename(&log, log.with_extension("log.1"));
    let mut cmd = Command::new(&daemon);
    cmd.process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log)?);
    spawn_and_wait(cmd, socket)
}

/// Starts `skiffd` beside this executable, in its own session, so closing
/// the window does not end it. Waits until the socket answers.
pub(crate) fn start_daemon(dir: &Path, socket: &Path, clear_stale: bool) -> Result<u32> {
    let exe = std::env::current_exe()?;
    let daemon = exe.with_file_name("skiffd");
    if !daemon.is_file() {
        bail!(
            "{} not found. Build it first: cargo build -p skiffd --target-dir target",
            daemon.display()
        );
    }
    if clear_stale && socket.exists() {
        // A socket file that no daemon answers.
        std::fs::remove_file(socket)?;
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("skiffd.log"))?;
    let mut cmd = Command::new(&daemon);
    cmd.env("SKIFF_SOCKET", socket)
        .env("SKIFF_WATCHER", "0")
        .env_remove(state::REAL_ENV)
        .current_dir(dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")))
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    spawn_and_wait(cmd, socket)
}

fn spawn_and_wait(mut cmd: Command, socket: &Path) -> Result<u32> {
    let mut child = cmd
        .spawn()
        .with_context(|| format!("start {}", Path::new(cmd.get_program()).display()))?;
    let pid = child.id();
    let until = Instant::now() + Duration::from_secs(15);
    while Instant::now() < until {
        if UnixStream::connect(socket).is_ok() {
            // The daemon is not waited on: it keeps running after the window.
            std::mem::forget(child);
            return Ok(pid);
        }
        if let Some(status) = child.try_wait()? {
            bail!(
                "skiffd exited with {status}. See {}",
                socket.with_extension("log").display()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!("skiffd did not open {}", socket.display())
}

/// Copies the `[agents]` table of the person's `projects.toml` into the
/// private one. Nothing else is copied. The person's file is only read.
fn mirror_agents(real: &Path, private: &Path) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(real) else {
        return Ok(());
    };
    let source: toml_edit::DocumentMut = text.parse()?;
    let agents = source.get("agents").cloned();
    let old = std::fs::read_to_string(private).unwrap_or_default();
    let mut doc: toml_edit::DocumentMut = old.parse()?;
    match agents {
        Some(a) => {
            doc.insert("agents", a);
        }
        None => {
            doc.remove("agents");
        }
    }
    let new = doc.to_string();
    if new != old {
        if let Some(parent) = private.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        std::fs::write(private, new)?;
    }
    Ok(())
}

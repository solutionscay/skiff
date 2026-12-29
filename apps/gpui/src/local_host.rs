//! This computer's skiff-host, paired with an accepted skiffd session.
//! The status check and Usage share one connection and one start deadline.
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use skiff_client::{
    Client,
    host::{
        HostConnection,
        data::{DataError, DataPlane},
        local::{HostSelection, ProcessControl},
    },
};
use skiff_core::socket::{data_socket, prepare_socket_dir};
use skiff_host_api::{Error, HostId};
use tokio::{sync::Mutex, time::sleep};

pub struct LocalHost {
    selection: HostSelection,
    host: HostId,
    session: Arc<Client>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    plane: Option<DataPlane>,
    started: Option<Instant>,
}

impl LocalHost {
    pub fn new(socket: PathBuf, host: HostId, session: Arc<Client>) -> Self {
        let id = skiff_core::config::config_path().with_file_name("local-host-id");
        Self {
            selection: HostSelection::new(socket, id),
            host,
            session,
            state: Mutex::default(),
        }
    }

    /// As in dataPlane.ts, recover even with Settings closed. The session's
    /// task list cancels this check when the connection retires.
    pub async fn watch(&self) {
        let mut wait = 1;
        while !self.session.is_closed() {
            let delay = match self.connection().await {
                Ok(_) => {
                    wait = 1;
                    5
                }
                Err(e) => {
                    if wait == 1 {
                        eprintln!("skiff-gpui: {e}");
                    }
                    let delay = wait;
                    wait = (wait * 2).min(30);
                    delay
                }
            };
            sleep(Duration::from_secs(delay)).await;
        }
    }

    pub async fn connection(&self) -> Result<Arc<HostConnection>, String> {
        let mut state = self.state.lock().await;
        if self.session.is_closed() {
            return Err(skiff_client::host::data::message(Error::TransportLost));
        }
        if let Some(plane) = &state.plane {
            let c = plane.connection();
            if !c.is_closed() {
                return Ok(c);
            }
        }
        state.plane = None;
        let plane = self.connect(&mut state).await?;
        let connection = plane.connection();
        state.plane = Some(plane);
        Ok(connection)
    }

    pub async fn current(&self, connection: &Arc<HostConnection>) -> bool {
        let state = self.state.lock().await;
        !self.session.is_closed()
            && state
                .plane
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(connection, &p.connection()))
    }

    async fn connect(&self, state: &mut State) -> Result<DataPlane, String> {
        let mut last = match self.selection.connect_data(&self.host).await {
            Ok(plane) => return Ok(plane),
            Err(e) if missing(&e) => e,
            Err(e) => return Err(failure(&e)),
        };
        // Never replace or signal a listener. Another app may still use it.
        let Some(control) = self.selection.process_control() else {
            return Err(failure(&last));
        };
        if self.session.is_closed()
            || state
                .started
                .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
        {
            return Err(failure(&last));
        }
        // connect_data also reports NotRunning when a peer drops Hello.
        // Only a missing or stale socket permits a start.
        match tokio::net::UnixStream::connect(data_socket(self.selection.socket())).await {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
            Ok(_) => {
                return self
                    .selection
                    .connect_data(&self.host)
                    .await
                    .map_err(|e| failure(&e));
            }
            Err(e) => return Err(failure(&e.into())),
        }
        state.started = Some(Instant::now());
        start(&control, self.selection.socket()).map_err(|e| {
            format!("Skiff cannot start the projects service on this computer ({e:#}). It tries again on its own.")
        })?;
        // A simultaneous launch can win the bind. Accept only the session's
        // Host id, regardless of which app started the listener.
        for _ in 0..50 {
            sleep(Duration::from_millis(100)).await;
            match self.selection.connect_data(&self.host).await {
                Ok(plane) => return Ok(plane),
                Err(e) if missing(&e) => last = e,
                Err(e) => return Err(failure(&e)),
            }
        }
        Err(failure(&last))
    }
}

fn missing(e: &anyhow::Error) -> bool {
    matches!(e.downcast_ref(), Some(DataError::NotRunning))
}

// Local messages from the desktop connection/data_plane.rs.
fn failure(e: &anyhow::Error) -> String {
    if missing(e) {
        return "The projects service did not start on this computer, so Skiff cannot show the projects. It starts the service again on its own.".into();
    }
    match e.downcast_ref::<Error>() {
        Some(Error::IdentityChanged { .. }) => "The projects service answers as another Skiff Host than the sessions service. Skiff sends it nothing and checks again on its own.",
        Some(Error::IncompatibleVersion { .. } | Error::MalformedContract { .. }) => "The projects service on this computer is from another Skiff build, and Skiff could not replace it. It checks again on its own.",
        _ => "Skiff cannot reach the projects service on this computer. It checks again on its own.",
    }.into()
}

fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("SKIFF_HOST_BIN") {
        return path.into();
    }
    if let Ok(exe) = std::env::current_exe() {
        let beside = exe.with_file_name("skiff-host");
        if beside.exists() {
            if std::env::var_os("APPIMAGE").is_some()
                && let Some(dir) = dirs::data_dir()
            {
                match copy_out(&beside, &dir.join("skiff/bin")) {
                    Ok(copy) => return copy,
                    Err(e) => eprintln!("skiff-host not copied out of the AppImage: {e:#}"),
                }
            }
            return beside;
        }
    }
    "skiff-host".into()
}

fn copy_out(src: &Path, dir: &Path) -> anyhow::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let dest = dir.join("skiff-host");
    let new = std::fs::read(src)?;
    if std::fs::read(&dest).is_ok_and(|old| old == new) {
        return Ok(dest);
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".skiff-host.{}.new", std::process::id()));
    std::fs::write(&tmp, new)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(tmp, &dest)?;
    Ok(dest)
}

/// --this-mac makes the child watch its parent and release its own socket
/// on exit. We only reap our child, including one that lost a bind race.
fn start(_local: &ProcessControl, session: &Path) -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    let log = data_socket(session).with_extension("log");
    prepare_socket_dir(&log)?;
    let _ = std::fs::rename(&log, log.with_extension("log.1"));
    let mut child = Command::new(binary())
        .arg("--session-socket")
        .arg(session)
        .arg("--this-mac")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(log)?)
        .process_group(0)
        .spawn()?;
    std::thread::Builder::new()
        .name("skiff-host reaper".into())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(())
}

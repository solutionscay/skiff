use std::{os::fd::{AsFd, AsRawFd, FromRawFd}, path::PathBuf};

use anyhow::{bail, Context, Result};
use clap::Parser;
use skiff_core::socket::{socket_path, BoundSocket};
use skiffd::{paths, pty, server, session::{reload, SessionPool}, shellenv, stop};
use tokio::net::UnixListener;
use tracing_subscriber::filter::LevelFilter;

/// The command line. Parsed before anything else: `--version`, `--help` and
/// a wrong argument print and exit without starting a daemon.
#[derive(Parser)]
#[command(name = "skiffd", version, about = "The Skiff daemon: owns every PTY and serves clients over a Unix socket")]
struct Args {
    /// Asked by a reload of a binary it may exec. With a handover file, it
    /// must also read that file.
    #[arg(long, hide = true, value_name = "FILE", num_args = 0..=1, conflicts_with = "adopt")]
    reload_info: Option<Option<PathBuf>>,
    /// Exec'd by a reload, with the handover file.
    #[arg(long, hide = true, value_name = "FILE")]
    adopt: Option<PathBuf>,
}

/// The daemon's log: stderr, and a line that cannot be written is dropped.
/// A log file on a full disk fails each write. tracing then prints the error
/// with `eprintln!`, which panics when stderr fails too, and a panic ends
/// skiffd and every session it holds (#325).
struct Log;

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How this process started.
enum Start {
    Fresh,
    /// Exec'd by a reload, with the handover file.
    Adopt(PathBuf),
}

fn main() -> Result<()> {
    let args = Args::parse();
    if let Some(file) = args.reload_info {
        println!("{}", serde_json::to_string(&reload::reload_info())?);
        if let Some(file) = file {
            reload::load(&file)?;
        }
        return Ok(());
    }
    let start = match args.adopt {
        Some(file) => Start::Adopt(file),
        None => Start::Fresh,
    };
    // Before the runtime starts any thread: it sets environment variables.
    // A reload kept the environment it set before.
    skiffd::session::protect_daemon()?;
    server::take_test_version();
    if let Start::Fresh = start {
        shellenv::import();
    }
    tokio::runtime::Runtime::new()?.block_on(run(start))
}

async fn run(start: Start) -> Result<()> {
    // The log can hold what programs print: only this account reads it. Only
    // a regular file: `/dev/null` or a terminal on stderr is not the daemon's.
    if let Ok(log) = std::io::stderr().as_fd().try_clone_to_owned().map(std::fs::File::from) {
        if log.metadata().is_ok_and(|m| m.is_file()) {
            let _ = log.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600));
        }
    }
    tracing_subscriber::fmt()
        .with_writer(|| Log)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        // RUST_LOG takes one level, such as `debug`. Anything else means info.
        .with_max_level(
            std::env::var("RUST_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(LevelFilter::INFO),
        )
        .init();

    let pool = SessionPool::new();
    let restored = matches!(start, Start::Fresh);
    let (listener, socket) = match start {
        Start::Fresh => {
            let path = socket_path();
            let (listener, socket) = bind(&path).await?;
            paths::set_socket(bound(&listener).unwrap_or(path));
            // Before the restore: it writes each session it brings back.
            skiffd::events::spawn(false);
            pool.restore();
            (listener, Some(socket))
        }
        Start::Adopt(file) => match adopt(&pool, &file) {
            Ok(listener) => {
                skiffd::events::spawn(true);
                // The socket file the old image bound, if the path names one.
                let socket = paths::listening().and_then(|p| BoundSocket::at(&p).ok());
                (listener, socket)
            }
            Err(e) => {
                // The sessions end with this process. The workspace file
                // still has their layout for the next start.
                tracing::error!("reload failed after exec; sessions are lost: {e:#}");
                let _ = std::fs::remove_file(&file);
                // Only the socket the old image listened on. A computed
                // path may belong to another daemon.
                if let Some(path) = paths::listening() {
                    let _ = std::fs::remove_file(path);
                }
                return Err(e);
            }
        },
    };
    // After the socket: it selects private or real state.
    skiffd::identity::init();
    pool.set_listener(listener.as_raw_fd());
    pool.spawn_saver();
    pool.spawn_idle_watcher();
    pool.spawn_away_watcher();
    pool.spawn_foreground_watcher();
    skiffd::session_log::spawn(pool.clone());
    skiffd::schedule::spawn();
    pool.spawn_queue(restored);
    skiffd::watcher::spawn(pool.clone());
    let path = paths::socket();
    tracing::info!("skiffd {} listening on {}", skiff_core::VERSION, path.display());
    match skiff_core::state::private_dir() {
        Some(d) => tracing::info!("private state in {}: not the live socket. {}=1 uses the real state", d.display(), skiff_core::state::REAL_ENV),
        None => tracing::info!("real state: {}", skiff_core::config::config_path().display()),
    }

    // SIGTERM and SIGINT from inside a session are ignored; see `stop`.
    let mut stops = stop::install()?;

    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                let pool = pool.clone();
                tokio::spawn(async move {
                    if let Err(e) = server::handle(stream, pool).await {
                        tracing::debug!("client closed: {e:#}");
                    }
                });
            }
            _ = stops.recv() => break,
        }
    }

    tracing::info!("skiffd shutting down");
    pool.save_now();
    skiffd::session_log::close(std::time::Duration::from_secs(2));
    skiffd::events::close(std::time::Duration::from_secs(2));
    // Only the socket this daemon listened on, if the path still names it.
    drop(listener);
    if let Some(socket) = socket {
        socket.release();
    }
    Ok(())
}

/// Binds the daemon socket at `path`. A live daemon there stops this one; a
/// stale socket of this account is a crash's leftover and is removed.
/// Anything else at `path` is refused and kept (see
/// [`skiff_core::socket::reclaim`]).
async fn bind(path: &std::path::Path) -> Result<(UnixListener, BoundSocket)> {
    use std::os::unix::fs::PermissionsExt;
    // The default folder must be this account's alone; it is never repaired.
    skiff_core::socket::prepare_socket_dir(path).with_context(|| format!("skiffd does not listen at {}", path.display()))?;
    skiff_core::socket::reclaim(path, "skiffd")?;
    let listener = UnixListener::bind(path).with_context(|| format!("bind {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok((listener, BoundSocket::at(path)?))
}

/// The path the listener is bound to.
fn bound(listener: &UnixListener) -> Option<PathBuf> {
    listener.local_addr().ok()?.as_pathname().map(PathBuf::from)
}

/// Takes over the sessions and the listening socket from the image this
/// process replaced. Skips the shell probe, the bind and the restore.
fn adopt(pool: &std::sync::Arc<SessionPool>, file: &std::path::Path) -> Result<UnixListener> {
    let handover = reload::load(file).with_context(|| format!("read {}", file.display()))?;
    let _ = std::fs::remove_file(file);
    let fd = handover.listener();
    if fd < 0 {
        bail!("the handover names no listening socket");
    }
    // SAFETY: the old image passed this fd on as its listener, and nothing
    // else here owns it.
    let listener = unsafe { std::os::unix::net::UnixListener::from_raw_fd(fd) };
    // The path the old image bound, which this build may not compute itself.
    let socket = listener.local_addr().ok().and_then(|a| a.as_pathname().map(PathBuf::from));
    match &socket {
        Some(socket) => paths::set_socket(socket.clone()),
        None => tracing::warn!("the handed-over listener has no path; panes get {}", paths::socket().display()),
    }
    if let Some(state) = handover.state().map(PathBuf::from) {
        paths::set_state(state);
    }
    pty::set_inherit(fd, false)?;
    listener.set_nonblocking(true)?;
    let listener = UnixListener::from_std(listener)?;
    pool.adopt(handover);
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use super::Args;
    use clap::{error::ErrorKind, Parser};
    use std::path::PathBuf;

    fn parse(args: &[&str]) -> Result<Args, ErrorKind> {
        Args::try_parse_from(std::iter::once("skiffd").chain(args.iter().copied())).map_err(|e| e.kind())
    }

    #[test]
    fn version_and_help_stop_before_the_daemon() {
        for a in ["--version", "-V"] {
            assert_eq!(parse(&[a]).err(), Some(ErrorKind::DisplayVersion), "{a}");
        }
        for a in ["--help", "-h"] {
            assert_eq!(parse(&[a]).err(), Some(ErrorKind::DisplayHelp), "{a}");
        }
    }

    #[test]
    fn unknown_flags_and_extra_arguments_are_errors() {
        assert_eq!(parse(&["--bogus"]).err(), Some(ErrorKind::UnknownArgument));
        assert_eq!(parse(&["extra"]).err(), Some(ErrorKind::UnknownArgument));
    }

    #[test]
    fn reload_forms_still_parse() {
        let a = parse(&[]).unwrap();
        assert!(a.reload_info.is_none() && a.adopt.is_none());
        assert_eq!(parse(&["--reload-info"]).unwrap().reload_info, Some(None));
        assert_eq!(parse(&["--reload-info", "/tmp/h"]).unwrap().reload_info, Some(Some(PathBuf::from("/tmp/h"))));
        assert_eq!(parse(&["--adopt", "/tmp/h"]).unwrap().adopt, Some(PathBuf::from("/tmp/h")));
        assert_eq!(parse(&["--adopt"]).err(), Some(ErrorKind::InvalidValue));
    }
}

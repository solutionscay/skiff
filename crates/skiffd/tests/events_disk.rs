//! A full disk (#325). On 2.3.3 a log line that could not be written ended
//! skiffd and every session: tracing printed the failure with `eprintln!`,
//! which panics when stderr fails. A log file on a full disk fails each write.
//! Here the log is a pipe with no reader: its writes fail the same way, on
//! any system and with no full disk.

use std::{
    os::fd::{FromRawFd, OwnedFd},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

use skiff_client::Client;
use skiff_core::session::SessionSpec;

mod common;

struct Daemon {
    child: Child,
    dir: PathBuf,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if common::stop(&mut self.child, &self.dir) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("skiff-events-disk-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The write end of a pipe whose read end is closed: each write fails.
fn dead_log() -> OwnedFd {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for the two descriptors, which this test owns.
    unsafe {
        assert_eq!(libc::pipe(fds.as_mut_ptr()), 0);
        libc::close(fds[0]);
        OwnedFd::from_raw_fd(fds[1])
    }
}

async fn start(dir: &Path) -> (Daemon, Client) {
    let child = Command::new(env!("CARGO_BIN_EXE_skiffd"))
        .env("SKIFF_SOCKET", dir.join("skiffd.sock"))
        .env("SKIFF_STATE", dir.join("workspace.json"))
        .env("SKIFF_CONFIG", dir.join("projects.toml"))
        .env("SKIFF_LEDGER", dir.join("ledger.db"))
        .env("SKIFF_SHELL_ENV", "0")
        .env("SKIFF_SCHEDULES", "0")
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(dead_log()))
        .spawn()
        .unwrap();
    let daemon = Daemon { child, dir: dir.to_path_buf() };
    for _ in 0..200 {
        if let Ok(c) = Client::connect(&dir.join("skiffd.sock")).await {
            return (daemon, c);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("skiffd did not start");
}

#[tokio::test]
async fn a_log_that_cannot_be_written_does_not_end_the_daemon() {
    let dir = scratch("dead-log");
    // The start logs the restore and the socket: both writes fail.
    let (mut daemon, c) = start(&dir).await;
    let s = c.create_session(SessionSpec { cwd: Some(dir.clone()), ..Default::default() }).await.unwrap();
    // A kill logs nothing by itself; the saver and the session log run meanwhile.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(daemon.child.try_wait().unwrap().is_none(), "skiffd ended");
    let list = c.session_list().await.unwrap();
    assert_eq!(list.sessions.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), [s.id.as_str()]);
}

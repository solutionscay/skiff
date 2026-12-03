//! #327: This Mac's service (`--this-mac`) ends with the app that started
//! it. An orphan from an earlier app run was used by the next run and could
//! no longer read the folders the app may read. Private fixtures only.
#![cfg(unix)]

use std::{path::PathBuf, process::{Command, Stdio}, time::{Duration, Instant}};

mod common;
use common::Guard;

#[test]
fn this_macs_service_stops_when_its_parent_quits() {
    let dir = PathBuf::from("/tmp").join(format!("hp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _guard = Guard(dir.clone());
    let session = dir.join("skiffd.sock");
    let data = skiff_core::socket::data_socket(&session);
    // The parent: starts the service, says its pid, waits until it listens,
    // and quits. The service is then an orphan, as after an app quit.
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(r#""$0" --session-socket "$1" --this-mac 2>>"$3" & echo $!; i=0; while [ ! -S "$2" ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i+1)); done"#)
        .arg(env!("CARGO_BIN_EXE_skiff-host"))
        .arg(&session)
        .arg(&data)
        .arg(dir.join("skiff-host.log"))
        .env("SKIFF_SOCKET", &session)
        .env("SKIFF_STATE", dir.join("workspace.json"))
        .env("SKIFF_CONFIG", dir.join("config/projects.toml"))
        .env("SKIFF_LEDGER", dir.join("ledger.db"))
        .env("HOME", &dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let pid: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    let log = || std::fs::read_to_string(dir.join("skiff-host.log")).unwrap_or_default();
    assert!(log().contains("listening on"), "the service never listened: {}", log());
    // Gone: no such process. Its new parent reaps it.
    let gone = || unsafe { libc::kill(pid, 0) != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) };
    let until = Instant::now() + Duration::from_secs(10);
    while !gone() {
        if Instant::now() > until {
            unsafe { libc::kill(pid, libc::SIGTERM) };
            panic!("the service outlived its parent");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(log().contains("the app that started it quit"), "{}", log());
}

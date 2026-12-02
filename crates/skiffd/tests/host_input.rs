//! #305: terminal input keeps its origin on the Host route, and a person's
//! keys stamp only the session of the Host that took them, though two Hosts
//! have a session with the same id.
#![cfg(target_os = "linux")]

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use std::sync::Arc;

use skiff_client::host::{
    local::{legacy_input, legacy_inventory, HostSelection, SelectedHost},
    HostConnection,
};
use skiff_host_api::InputOrigin;

mod common;

struct Daemon {
    child: Child,
    dir: PathBuf,
    /// Kept so its connection stays up.
    host: Option<SelectedHost>,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.host.take();
        if common::stop(&mut self.child, &self.dir) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// The id both Hosts restore.
const ID: &str = "c0111de0c0de";

/// A daemon that restores one shell session with the id [`ID`].
async fn host(name: &str) -> (Daemon, Arc<HostConnection>) {
    let dir = PathBuf::from("/tmp").join(format!("skhi-{name}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("config")).unwrap();
    let entry = serde_json::json!({ "id": ID, "name": ID, "role": "shell", "cwd": dir, "cols": 80, "rows": 24 });
    std::fs::write(dir.join("workspace.json"), serde_json::json!({ "groups": [], "sessions": [entry] }).to_string()).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_skiffd"))
        .env("SKIFF_SOCKET", dir.join("skiffd.sock"))
        .env("SKIFF_STATE", dir.join("workspace.json"))
        .env("SKIFF_CONFIG", dir.join("config/projects.toml"))
        .env("SKIFF_LEDGER", dir.join("ledger.db"))
        .env("SKIFF_SHELL_ENV", "0")
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut daemon = Daemon { child, dir: dir.clone(), host: None };
    wait_for(&dir.join("skiffd.sock")).await;
    let selection = HostSelection::new(dir.join("skiffd.sock"), dir.join("bootstrap-id"));
    let mut pending = selection.connect().await.unwrap();
    pending.daemon_info().await.unwrap();
    let host = pending.activate().await.unwrap();
    let c = host.connection();
    daemon.host = Some(host);
    (daemon, c)
}

async fn wait_for(socket: &Path) {
    let until = Instant::now() + Duration::from_secs(10);
    while skiff_client::Client::connect(socket).await.is_err() {
        assert!(Instant::now() < until, "skiffd did not start");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The Host's `last_person_input_at` for [`ID`].
async fn stamp(c: &HostConnection) -> Option<u64> {
    let all = legacy_inventory(c).await.unwrap();
    all.iter().find(|s| s.id == ID).expect("the restored session").last_person_input_at
}

/// Input is queued without a reply: read until `ok` holds.
async fn until(c: &HostConnection, what: &str, ok: impl Fn(Option<u64>) -> bool) -> Option<u64> {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let now = stamp(c).await;
        if ok(now) {
            return now;
        }
        assert!(Instant::now() < until, "{what}: {now:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn input_origin_survives_the_host_route_and_colliding_ids_stamp_separately() {
    let (_a_daemon, a) = host("a").await;
    let (_b_daemon, b) = host("b").await;
    assert_ne!(a.hello().host.host_id, b.hello().host.host_id);
    assert_eq!((stamp(&a).await, stamp(&b).await), (None, None));
    // A program's input on A, then a person's on B: only B stamps.
    legacy_input(&a, ID, b"true\n".to_vec(), InputOrigin::Program).unwrap();
    legacy_input(&b, ID, b"x".to_vec(), InputOrigin::Terminal).unwrap();
    let on_b = until(&b, "B's key", |s| s.is_some()).await;
    // A's program input reached the PTY before B's key was read back.
    legacy_input(&a, ID, b"\x15".to_vec(), InputOrigin::Program).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stamp(&a).await, None, "a program's input on A, or B's key, stamped A");
    // A person's key on A stamps A and leaves B's stamp as it was.
    legacy_input(&a, ID, b"y".to_vec(), InputOrigin::Terminal).unwrap();
    until(&a, "A's key", |s| s.is_some()).await;
    assert_eq!(stamp(&b).await, on_b);
}

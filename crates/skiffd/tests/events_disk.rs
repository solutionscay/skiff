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
    start_with(dir, &[], Stdio::from(dead_log())).await
}

async fn start_with(dir: &Path, env: &[(&str, String)], log: Stdio) -> (Daemon, Client) {
    let child = Command::new(env!("CARGO_BIN_EXE_skiffd"))
        .env("SKIFF_SOCKET", dir.join("skiffd.sock"))
        .env("SKIFF_STATE", dir.join("workspace.json"))
        .env("SKIFF_CONFIG", dir.join("projects.toml"))
        .env("SKIFF_LEDGER", dir.join("ledger.db"))
        .env("SKIFF_SHELL_ENV", "0")
        .env("SKIFF_SCHEDULES", "0")
        .env("SKIFF_WATCHER", "0")
        .env("SHELL", "/bin/sh")
        .envs(env.iter().map(|(k, v)| (k.to_string(), v.clone())))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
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

fn sleeper(dir: &Path) -> SessionSpec {
    SessionSpec { command: Some("/bin/sleep".into()), args: vec!["600".into()], cwd: Some(dir.to_path_buf()), ..Default::default() }
}

/// Every event of the log, in order.
async fn all(c: &Client) -> Vec<skiff_core::events::LogEvent> {
    let mut out = Vec::new();
    loop {
        let page = c.events_read(out.last().map_or(0, |e: &skiff_core::events::LogEvent| e.seq), None, Vec::new()).await.unwrap();
        if page.events.is_empty() {
            return out;
        }
        out.extend(page.events);
    }
}

async fn state(c: &Client) -> skiff_core::events::LogStatus {
    c.events_status().await.unwrap().expect("this skiffd has an event log")
}

/// #325, injected: each commit of the log fails as on a full disk. The
/// reserve is spent first, then the log is degraded. The sessions take
/// input. With the failure gone, one `log.gap` (`disk`) says the count, and
/// the state is `ok` within 10 s of the next try.
#[tokio::test]
async fn a_full_log_spends_its_reserve_then_is_degraded_and_one_gap_says_the_count() {
    use skiff_core::events::{DEGRADED, LOG_GAP, OK, SESSION_CREATED};
    use std::time::Instant;

    async fn through_creation(c: &Client, id: &str) -> Vec<skiff_core::events::LogEvent> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let events = all(c).await;
            if events.iter().any(|e| e.kind == SESSION_CREATED && e.session.as_deref() == Some(id)) {
                return events;
            }
            assert!(Instant::now() < until, "missing creation event for {id}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn wait_for_reserve(path: &Path) {
        // The writer creates the file before it fills it in 64 KiB chunks.
        let until = Instant::now() + Duration::from_secs(15);
        while !std::fs::metadata(path).is_ok_and(|m| m.len() == 8 * 1024 * 1024) {
            assert!(Instant::now() < until, "missing full 8 MiB reserve: {:?}", std::fs::metadata(path).map(|m| m.len()));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    let dir = scratch("full-log");
    let flag = dir.join("fail");
    let retry = dir.join("retry");
    let reserve = dir.join("events.reserve");
    let env = [
        ("SKIFF_EVENTS_FAIL", format!("commit:{}", flag.display())),
        ("SKIFF_EVENTS_HOLD", format!("queue:{}", retry.display())),
    ];
    let (_daemon, c) = start_with(&dir, &env, Stdio::null()).await;
    let first = c.create_session(sleeper(&dir)).await.unwrap();
    let before = through_creation(&c, &first.id).await.len();
    wait_for_reserve(&reserve).await;
    assert_eq!(state(&c).await.state, OK);
    assert!(!dir.join("events.db-shm").exists(), "the log maps no index file");

    // The disk is full from here.
    std::fs::write(&flag, "").unwrap();
    let mut made = Vec::new();
    for _ in 0..5 {
        made.push(c.create_session(sleeper(&dir)).await.unwrap().id);
    }
    let began = Instant::now();
    while state(&c).await.state != DEGRADED {
        assert!(began.elapsed() < Duration::from_secs(2), "the log is degraded at its first failed commit");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!reserve.exists(), "the reserve is spent before the log is degraded");
    let st = state(&c).await;
    assert!(st.why.as_deref().is_some_and(|w| w.contains("is full")), "{:?}", st.why);
    assert!(st.failure.as_ref().is_some_and(|f| f.recovered_at.is_none()), "{:?}", st.failure);
    // Sessions run and take input while the log does not write.
    let cat = c.create_session(SessionSpec { command: Some("/bin/cat".into()), cwd: Some(dir.clone()), ..Default::default() }).await.unwrap();
    made.push(cat.id.clone());
    c.write(&cat.id, b"still here\n".to_vec(), skiff_core::protocol::InputOrigin::Program).await.unwrap();
    let list = c.session_list().await.unwrap();
    assert_eq!(list.sessions.len(), 2 + made.len() - 1, "every session runs");
    // Stop at the next commit. The same writer answers status requests, so
    // its reply after release proves that the retry ran with the fault set.
    std::fs::write(&retry, "").unwrap();
    let held = retry.with_extension("held");
    let reached = tokio::time::timeout(Duration::from_secs(15), async {
        while !held.exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await;
    std::fs::remove_file(&retry).unwrap();
    reached.expect("the log did not retry the commit");
    let retried = state(&c).await;
    assert_eq!(retried.state, DEGRADED);
    assert!(retried.why.as_deref().is_some_and(|w| w.contains("is full")), "{retried:?}");

    // Space is back.
    std::fs::remove_file(&flag).unwrap();
    let began = Instant::now();
    while state(&c).await.state != OK {
        assert!(began.elapsed() < Duration::from_secs(12), "ok within 10 s, the time of one try");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let after = c.create_session(sleeper(&dir)).await.unwrap();
    let events = through_creation(&c, &after.id).await;
    let gaps: Vec<_> = events.iter().filter(|e| e.kind == LOG_GAP).collect();
    assert_eq!(gaps.len(), 1, "one gap: {gaps:?}");
    assert_eq!(gaps[0].data["reason"], "disk");
    let lost = gaps[0].data["lost"].as_u64().unwrap();
    // Each session made while the log did not write is one event that is not in it.
    let created = |id: &str| events.iter().any(|e| e.kind == SESSION_CREATED && e.session.as_deref() == Some(id));
    assert!(created(&first.id) && created(&after.id));
    assert!(made.iter().all(|id| !created(id)), "nothing is written late");
    assert_eq!(lost, made.len() as u64, "each session made while the log did not write is one event lost");
    // The numbers have no hole: the gap is the next event after the last one written.
    assert!(events.windows(2).all(|w| w[1].seq == w[0].seq + 1));
    assert_eq!(events[before].kind, LOG_GAP, "the gap comes first");
    let st = state(&c).await;
    let failure = st.failure.expect("the last failure stays");
    assert!(failure.recovered_at.is_some());
    assert_eq!(failure.lost, lost);
    wait_for_reserve(&reserve).await;
}

/// #333: a write of the workspace file that stalls holds no request, also
/// while a reload waits. Before, the saver held the reload gate through the
/// write, the reload waited for the gate, and each request waited behind it.
#[tokio::test]
async fn a_workspace_write_that_stalls_holds_no_request_while_a_reload_waits() {
    tokio::time::timeout(Duration::from_secs(30), stalled_save()).await.expect("stalled save or reload timed out");
}

async fn stalled_save() {
    let dir = scratch("stalled-save");
    let pause = dir.join("pause.sock");
    let env = [("SKIFF_TEST_PAUSE_SAVE", pause.display().to_string())];
    let (_daemon, c) = start_with(&dir, &env, Stdio::null()).await;
    let s = c.create_session(sleeper(&dir)).await.unwrap();
    let file = dir.join("workspace.json");
    while !std::fs::read_to_string(&file).is_ok_and(|text| text.contains(&s.id)) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Pause only the next save. Accept confirms the saver reached the write.
    let listener = tokio::net::UnixListener::bind(&pause).unwrap();
    c.rename_session(&s.id, "stalls").await.unwrap();
    let (held, _) = listener.accept().await.unwrap();
    drop(listener);
    let socket = dir.join("skiffd.sock");
    let reload = {
        let socket = socket.clone();
        tokio::spawn(async move { Client::connect(&socket).await.unwrap().reload(None).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    for round in 0..3 {
        let asked = async {
            let c = Client::connect(&socket).await.unwrap();
            c.ping().await.unwrap();
            c.session_list().await.unwrap().sessions.len()
        };
        let n = tokio::time::timeout(Duration::from_secs(2), asked).await.unwrap_or_else(|_| panic!("round {round}: no answer in 2 s"));
        assert_eq!(n, 1);
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(!reload.is_finished(), "reload did not wait for the stalled save");
    drop(held);
    let _ = reload.await.unwrap();
    // The reload went through, or failed and left the daemon as it was: the session is there.
    for _ in 0..100 {
        if let Ok(c) = Client::connect(&socket).await {
            if let Ok(list) = c.session_list().await {
                assert_eq!(list.sessions.iter().map(|i| i.name.clone()).collect::<Vec<_>>(), [Some("stalls".to_string())]);
                let saved = std::fs::read_to_string(&file).unwrap();
                assert!(saved.contains("stalls"), "the workspace file is whole, with the last change");
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("skiffd did not answer after the write ended");
}

/// The session log's schema as skiffd 0.6.60 made it: with a WAL.
const OLD_LOG: &str = "
PRAGMA auto_vacuum = INCREMENTAL;
PRAGMA journal_mode = WAL;
CREATE TABLE sessions (id TEXT NOT NULL, started_at INTEGER NOT NULL, ended_at INTEGER, actor TEXT, agent TEXT, name TEXT, cwd TEXT NOT NULL, PRIMARY KEY (id, started_at));
CREATE TABLE transitions (session TEXT NOT NULL, at INTEGER NOT NULL, state TEXT NOT NULL, cause TEXT, kind TEXT, msg TEXT, code INTEGER);
CREATE INDEX transitions_at ON transitions(at);
CREATE INDEX transitions_session ON transitions(session, at);
PRAGMA user_version = 1;
";

/// The file's journal mode from its header: 2 is a WAL, 1 a rollback journal.
fn header_mode(file: &Path) -> u8 {
    std::fs::read(file).ok().and_then(|b| b.get(18).copied()).unwrap_or(0)
}

/// #325, cause B: the session log has no WAL, so no index file is mapped
/// into skiffd or into a reader. A file an older skiffd made is changed at
/// the start and keeps its rows. A reader that opens the log as skiff-host
/// does, again and again while skiffd writes it, reads each row and never
/// gets an error.
#[tokio::test]
async fn the_session_log_has_no_mapped_index_and_a_reader_reads_it_while_skiffd_writes() {
    use rusqlite::{Connection, OpenFlags, TransactionBehavior};
    let dir = scratch("log-reader");
    let file = dir.join("session-log.db");
    let now = skiff_core::session::now_ms() as i64;
    let old = Connection::open(&file).unwrap();
    old.execute_batch(OLD_LOG).unwrap();
    old.execute("INSERT INTO sessions (id, started_at, ended_at, cwd) VALUES ('old', ?1, ?2, '/')", [now - 2000, now - 1000]).unwrap();
    old.execute("INSERT INTO transitions (session, at, state) VALUES ('old', ?1, 'start'), ('old', ?2, 'exit')", [now - 2000, now - 1000]).unwrap();
    drop(old);
    assert_eq!(header_mode(&file), 2, "the old file has a WAL");
    let (_daemon, c) = start_with(&dir, &[], Stdio::null()).await;
    for _ in 0..100 {
        if header_mode(&file) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(header_mode(&file), 1, "the start takes the file out of WAL mode");

    // The reader: skiff-host's open (`skiff-host/src/session_log.rs::read`), kept open, one snapshot for each read.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = {
        let (file, stop) = (file.clone(), stop.clone());
        std::thread::spawn(move || -> Result<(u64, i64), String> {
            let mut conn = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| e.to_string())?;
            conn.busy_timeout(Duration::from_secs(2)).map_err(|e| e.to_string())?;
            let (mut reads, mut seen) = (0, 0);
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred).map_err(|e| e.to_string())?;
                let sessions: i64 = tx.query_row("SELECT count(*) FROM sessions", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                let rows: i64 = tx.query_row("SELECT count(*) FROM transitions", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if sessions < seen || rows < sessions {
                    return Err(format!("{sessions} sessions after {seen}, {rows} rows"));
                }
                seen = sessions;
                reads += 1;
            }
            Ok((reads, seen))
        })
    };
    for _ in 0..20 {
        c.create_session(sleeper(&dir)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // skiffd wrote each session while the reader read.
    let count = || Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(|c| c.query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))).unwrap_or(0);
    for _ in 0..100 {
        if count() == 21 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let (reads, seen) = reader.join().unwrap().expect("the reader never gets an error");
    assert_eq!(count(), 21, "the old session and the 20 new ones");
    assert!(reads > 20 && seen > 1, "{reads} reads, {seen} sessions seen");
    for side in ["session-log.db-shm", "session-log.db-wal", "events.db-shm"] {
        assert!(!dir.join(side).exists(), "{side}");
    }
}

/// A program that takes text as an agent does: each line is a turn of one
/// second, and it keeps each line it took in the file `argv[1]`.
#[cfg(target_os = "linux")]
const AGENT: &str = r#"
import os, signal, sys, time
signal.signal(signal.SIGTTOU, signal.SIG_IGN)
os.setpgid(0, 0)
os.tcsetpgrp(0, os.getpgrp())
print("ready", flush=True)
for line in sys.stdin:
    with open(sys.argv[1], "a") as f:
        f.write(line)
    end = time.time() + 1.0
    while time.time() < end:
        print("working", flush=True)
        time.sleep(0.2)
    print("done", flush=True)
"#;

/// Writes fill files in `dir` until the volume takes no byte more. Returns
/// the bytes that are free after it.
#[cfg(target_os = "linux")]
fn fill(dir: &Path, round: u32) -> u64 {
    use std::io::Write;
    for (name, size) in [("big", 1024 * 1024), ("small", 4096), ("tail", 1)] {
        let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("fill-{round}.{name}"))) else { continue };
        let block = vec![0u8; size];
        while f.write_all(&block).and_then(|()| f.flush()).is_ok() {}
    }
    skiff_core::state::free_bytes(dir).unwrap_or(u64::MAX)
}

/// #325, the real thing: `disk_zero`. Run on Linux with two small mounted
/// volumes, the first for the state folder and the second for the ledger:
///
///   SKIFF_DISK_ZERO=/mnt/state:/mnt/ledger cargo test -p skiffd --test events_disk disk_zero -- --nocapture
///
/// With the state volume at 0 bytes, after the reserve was spent: each
/// request answers within 2 s, each session runs and takes input, a task
/// pane ends its turn and the watcher tells the Skipper, and `skiff status`
/// exits 3 and names the file and the free space. With the ledger's volume
/// at 0: `skiff ledger update` works or exits 13. With the space back,
/// everything is `ok` and no repair is needed.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn disk_zero() {
    use skiff_core::events::{DEGRADED, LOG_GAP, OK};
    let Some(volumes) = std::env::var_os("SKIFF_DISK_ZERO") else {
        eprintln!("not run: SKIFF_DISK_ZERO=STATE_VOLUME:LEDGER_VOLUME is not set");
        return;
    };
    let volumes = volumes.to_string_lossy().to_string();
    let (state_dir, ledger_dir) = volumes.split_once(':').map(|(a, b)| (PathBuf::from(a), PathBuf::from(b))).expect("STATE_VOLUME:LEDGER_VOLUME");
    let cli = Path::new(env!("CARGO_BIN_EXE_skiffd")).with_file_name("skiff");
    assert!(cli.is_file(), "build skiff-cli first");
    // The socket, the daemon's log and the watcher's log are on a disk with room, as on the Host of the incident.
    let dir = scratch("disk-zero");
    std::fs::write(dir.join("agent.py"), AGENT).unwrap();
    let socket = dir.join("skiffd.sock");
    let env: Vec<(&str, String)> = vec![
        ("SKIFF_SOCKET", socket.display().to_string()),
        ("SKIFF_STATE", state_dir.join("workspace.json").display().to_string()),
        ("SKIFF_CONFIG", state_dir.join("projects.toml").display().to_string()),
        ("SKIFF_LEDGER", ledger_dir.join("ledger.db").display().to_string()),
    ];
    let log = std::fs::File::create(dir.join("skiffd.log")).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_skiffd"))
        .envs(env.iter().map(|(k, v)| (k.to_string(), v.clone())))
        .env("SKIFF_SHELL_ENV", "0")
        .env("SKIFF_SCHEDULES", "0")
        .env_remove("SKIFF_WATCHER")
        .env_remove("SKIFF_SESSION")
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log))
        .spawn()
        .unwrap();
    let mut daemon = Daemon { child, dir: dir.clone() };
    let mut c = None;
    for _ in 0..200 {
        if let Ok(client) = Client::connect(&socket).await {
            c = Some(client);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let c = c.expect("skiffd did not start");
    let agent = |name: &str| SessionSpec {
        name: Some(name.into()),
        command: Some("python3".into()),
        args: vec!["-u".into(), dir.join("agent.py").display().to_string(), dir.join(format!("{name}.log")).display().to_string()],
        cwd: Some(dir.clone()),
        ..Default::default()
    };
    let skipper = c.coordinator(skiff_client::Coordinator { spec: Some(agent("skipper")), ..Default::default() }).await.unwrap().unwrap().session.id;
    let worker = c.create_session(agent("worker")).await.unwrap().id;
    let cat = c.create_session(SessionSpec { command: Some("/bin/cat".into()), cwd: Some(dir.clone()), ..Default::default() }).await.unwrap().id;
    let skiff = |args: &[&str]| -> (i32, String) {
        let out = Command::new(&cli).args(args).envs(env.iter().map(|(k, v)| (k.to_string(), v.clone()))).env("SKIFF_SESSION", &skipper).stdin(Stdio::null()).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let took = || std::fs::read_to_string(dir.join("skipper.log")).unwrap_or_default();
    let alive = |d: &mut Daemon| d.child.try_wait().unwrap().is_none();
    // The agents are in front and quiet, and the watcher runs.
    for _ in 0..150 {
        let all = c.list_sessions().await.unwrap();
        let ready = all.iter().filter(|s| s.name.is_some()).all(|s| s.state == skiff_core::session::SessionState::Idle && s.foreground_program.as_deref().is_some_and(|p| p.to_lowercase().contains("python")));
        if ready && std::fs::read_to_string(dir.join("skiffd.watch.log")).is_ok_and(|l| l.contains("watching for")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let reserve = state_dir.join("events.reserve");
    for _ in 0..150 {
        if reserve.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(reserve.exists(), "the reserve is on the state volume");
    let (_, status) = skiff(&["status"]);
    eprintln!("== before the fill: {} free\n{status}", skiff_core::state::free_bytes(&state_dir).unwrap_or(0));

    // The state volume fills. The next commit spends the reserve.
    eprintln!("== the state volume is full: {} free", fill(&state_dir, 1));
    for i in 0..300 {
        if !reserve.exists() {
            break;
        }
        if i % 10 == 0 {
            c.create_session(SessionSpec { command: Some("/bin/sleep".into()), args: vec!["600".into()], cwd: Some(dir.clone()), ..Default::default() }).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!reserve.exists(), "the reserve is spent at the first write that finds the disk full");
    eprintln!("== the reserve is spent: {} free, the log is {}", skiff_core::state::free_bytes(&state_dir).unwrap_or(0), state(&c).await.state);
    // The volume fills again, to 0 bytes.
    let free = fill(&state_dir, 2);
    eprintln!("== the state volume is full again: {free} free");
    let sessions = c.list_sessions().await.unwrap().len();
    let began = std::time::Instant::now();
    while state(&c).await.state != DEGRADED {
        assert!(began.elapsed() < Duration::from_secs(60), "the log is not degraded at {free} bytes free");
        c.create_session(SessionSpec { command: Some("/bin/sleep".into()), args: vec!["600".into()], cwd: Some(dir.clone()), ..Default::default() }).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(alive(&mut daemon), "skiffd ended");
    // The log gave back what it could (its WAL). The volume fills to 0 bytes a last time.
    let free = fill(&state_dir, 3);
    eprintln!("== the log is degraded, and the state volume has {free} free");
    // A copy-on-write file system keeps blocks that `statvfs` counts as free. With `SKIFF_DISK_ZERO_FREE=any` the count is only printed.
    if std::env::var_os("SKIFF_DISK_ZERO_FREE").is_none() {
        assert_eq!(free, 0);
    }

    // Each request answers within 2 s by this test's clock.
    let input_gen = c.list_sessions().await.unwrap().iter().find(|s| s.id == cat).map(|s| s.input_gen).unwrap();
    for round in 0..3 {
        let timed = |what: &'static str, began: std::time::Instant| {
            let took = began.elapsed();
            eprintln!("   {what}: {} ms", took.as_millis());
            assert!(took < Duration::from_secs(2), "round {round}: {what} took {took:?}");
        };
        let t = std::time::Instant::now();
        let fresh = Client::connect(&socket).await.unwrap();
        fresh.ping().await.unwrap();
        timed("ping", t);
        let t = std::time::Instant::now();
        assert!(fresh.list_sessions().await.unwrap().len() >= sessions);
        timed("list", t);
        let t = std::time::Instant::now();
        fresh.submit(&cat, format!("line {round}").into_bytes(), false, true, input_gen + round).await.unwrap();
        timed("submit", t);
        let t = std::time::Instant::now();
        assert_eq!(fresh.events_status().await.unwrap().unwrap().state, DEGRADED);
        timed("events_status", t);
    }
    // Each session runs and takes input.
    let live = c.list_sessions().await.unwrap();
    assert!(live.iter().all(|s| s.state != skiff_core::session::SessionState::Done), "a session ended");
    c.write(&cat, b"typed\n".to_vec(), skiff_core::protocol::InputOrigin::Terminal).await.unwrap();
    // A task pane ends its turn, and the watcher still tells the Skipper.
    let (code, out) = skiff(&["ledger", "add", "--pane", &worker, "--project", "p", "--task", "work", "--send", "--enter"]);
    assert_eq!(code, 0, "{out}");
    let began = std::time::Instant::now();
    while !took().contains("(notice ") {
        assert!(began.elapsed() < Duration::from_secs(60), "the watcher told the Skipper nothing\n{}", std::fs::read_to_string(dir.join("skiffd.watch.log")).unwrap_or_default());
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    eprintln!("== the Skipper took: {}", took().trim());
    eprintln!("== the watcher's log:\n{}", std::fs::read_to_string(dir.join("skiffd.watch.log")).unwrap_or_default());
    assert!(took().contains("pane worker ") && took().contains(" is idle."));
    // `skiff status` exits 3 and names the file and the free space.
    let (code, status) = skiff(&["status"]);
    eprintln!("== skiff status at 0 bytes: exit {code}\n{status}");
    assert_eq!(code, 3, "{status}");
    let line = status.lines().find(|l| l.starts_with("events ")).unwrap_or_default();
    assert!(line.contains("degraded") && line.contains(&state_dir.display().to_string()) && line.contains("free "), "{line}");
    eprintln!("== the state volume has {} free", skiff_core::state::free_bytes(&state_dir).unwrap_or(u64::MAX));

    // The ledger's volume at 0 bytes.
    let uid = serde_json::from_str::<serde_json::Value>(&skiff(&["ledger", "ls", "--json"]).1).ok().and_then(|v| v.as_array().and_then(|a| a.iter().find(|r| r["kind"] == "task").and_then(|r| r["uid"].as_str().map(String::from)))).expect("the task's row");
    eprintln!("== the ledger's volume is full: {} free", fill(&ledger_dir, 1));
    for state in ["blocked", "sent", "done"] {
        let (code, out) = skiff(&["ledger", "update", &uid, "--state", state]);
        eprintln!("   ledger update --state {state}: exit {code} {}", out.trim());
        assert!(code == 0 || code == 13, "{code} {out}");
        assert!(!out.contains("disk I/O error"), "{out}");
        if code == 13 {
            assert!(out.contains("skiff: the disk that holds") && out.contains("is full"), "{out}");
        }
    }
    let (code, out) = skiff(&["ledger", "ls"]);
    eprintln!("   ledger ls: exit {code}");
    assert!(!out.contains("disk I/O error"), "{out}");
    assert!(alive(&mut daemon), "skiffd ended");

    // The fill files go: everything is ok, with no repair step.
    for (d, rounds) in [(&state_dir, 3), (&ledger_dir, 1)] {
        for round in 1..=rounds {
            for name in ["big", "small", "tail"] {
                let _ = std::fs::remove_file(d.join(format!("fill-{round}.{name}")));
            }
        }
    }
    let began = std::time::Instant::now();
    while state(&c).await.state == DEGRADED {
        assert!(began.elapsed() < Duration::from_secs(15), "the log does not write again");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    eprintln!("== the space is back: the log is {} after {} ms", state(&c).await.state, began.elapsed().as_millis());
    let (code, out) = skiff(&["ledger", "update", &uid, "--state", "done"]);
    assert_eq!(code, 0, "{out}");
    let id = took().rsplit_once("(notice ").map(|(_, id)| id.trim().trim_end_matches(')').to_string()).unwrap();
    assert_eq!(skiff(&["inbox", "ack", &id]).0, 0);
    let after = c.create_session(SessionSpec { command: Some("/bin/sleep".into()), args: vec!["600".into()], cwd: Some(dir.clone()), ..Default::default() }).await.unwrap();
    let mut events = all(&c).await;
    for _ in 0..100 {
        if events.iter().any(|e| e.session.as_deref() == Some(after.id.as_str())) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        events = all(&c).await;
    }
    let gaps: Vec<_> = events.iter().filter(|e| e.kind == LOG_GAP && e.data["reason"] == "disk").collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0].data["lost"].as_u64().unwrap() > 0);
    assert!(events.windows(2).all(|w| w[1].seq == w[0].seq + 1));
    let st = state(&c).await;
    assert!(st.state == OK || st.state == skiff_core::events::LOW, "{}", st.state);
    let mut last = (0, String::new());
    for _ in 0..30 {
        last = skiff(&["status"]);
        if last.0 == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    eprintln!("== skiff status with the space back: exit {}\n{}", last.0, last.1);
    assert_eq!(last.0, 0, "{}", last.1);
    for side in ["session-log.db-shm", "events.db-shm"] {
        assert!(!state_dir.join(side).exists(), "{side}");
    }
    assert!(alive(&mut daemon), "skiffd ended");
}

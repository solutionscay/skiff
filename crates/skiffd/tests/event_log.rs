//! The event log (#317), on a private daemon: numbers with no gap and no
//! repeat, replay after a consumer stops, take-over, a daemon killed at each
//! step of a commit, reset, reload, the four cases of the file at start,
//! health while the writer is held, and an older `skiff` and skiffd.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use skiff_client::Client;
use skiff_core::{
    events::{After, LogEvent, LogMessage, DAEMON_RELOADED, DAEMON_STARTED, DEGRADED, FEATURE, LOG_GAP, OFF, OK, RESET, SESSION_CREATED, WAIT_BEGAN, WAIT_ENDED},
    session::SessionSpec,
};
use tokio::sync::mpsc::UnboundedReceiver;

mod common;

/// A wait that `unblock` ends: one `wait.began` and one `wait.ended`.
const CAUSE: &str = "send not confirmed: test";

struct Daemon {
    child: Child,
    dir: PathBuf,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let stopped = common::stop(&mut self.child, &self.dir);
        if std::thread::panicking() {
            eprintln!("{}", std::fs::read_to_string(self.dir.join("daemon.log")).unwrap_or_default());
        }
        if stopped {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("skiff-el-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn this() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_skiffd"))
}

fn private(cmd: &mut Command, dir: &Path) {
    cmd.env("SKIFF_SOCKET", dir.join("skiffd.sock"))
        .env("SKIFF_STATE", dir.join("workspace.json"))
        .env("SKIFF_CONFIG", dir.join("projects.toml"))
        .env("SKIFF_LEDGER", dir.join("ledger.db"))
        .env("SKIFF_SHELL_ENV", "0")
        .env("SKIFF_SCHEDULES", "0")
        .env("SKIFF_WATCHER", "0")
        .env("SHELL", "/bin/sh");
}

/// Starts `bin` on `dir`'s private socket and waits until it answers.
async fn start_bin(dir: &Path, bin: &Path, env: &[(&str, String)]) -> Daemon {
    let log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("daemon.log")).unwrap();
    let mut cmd = Command::new(bin);
    private(&mut cmd, dir);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).spawn().unwrap();
    let daemon = Daemon { child, dir: dir.to_path_buf() };
    connect(dir).await;
    daemon
}

async fn start(dir: &Path, env: &[(&str, String)]) -> Daemon {
    start_bin(dir, &this(), env).await
}

async fn connect(dir: &Path) -> Client {
    for _ in 0..200 {
        if let Ok(c) = Client::connect(&dir.join("skiffd.sock")).await {
            if c.ping().await.is_ok() {
                return c;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("skiffd did not answer");
}

/// Stops the daemon through its socket and keeps its folder.
fn stop(mut daemon: Daemon) {
    assert!(common::stop(&mut daemon.child, &daemon.dir));
    std::mem::forget(daemon);
}

async fn sleeper(c: &Client, dir: &Path) -> String {
    let spec = SessionSpec { command: Some("/bin/sleep".into()), args: vec!["600".into()], cwd: Some(dir.to_path_buf()), ..Default::default() };
    c.create_session(spec).await.unwrap().id
}

async fn wait_cycle(c: &Client, id: &str) {
    c.needs_you(id, CAUSE).await.unwrap();
    c.unblock(id).await.unwrap();
}

/// Every event the log keeps, by pages.
async fn all(c: &Client) -> Vec<LogEvent> {
    let mut out: Vec<LogEvent> = Vec::new();
    loop {
        let page = c.events_read(out.last().map_or(0, |e| e.seq), None, Vec::new()).await.unwrap();
        if page.events.is_empty() {
            return out;
        }
        out.extend(page.events);
    }
}

/// Polls until the log holds `n` events of `kind`.
async fn until_kind(c: &Client, kind: &str, n: usize) -> Vec<LogEvent> {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let events = all(c).await;
        if events.iter().filter(|e| e.kind == kind).count() >= n {
            return events;
        }
        assert!(Instant::now() < until, "no {n} {kind} in {:?}", events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn page(pages: &mut UnboundedReceiver<LogMessage>) -> LogMessage {
    tokio::time::timeout(Duration::from_secs(10), pages.recv()).await.expect("a page in 10 s").expect("the connection is open")
}

async fn events_of(pages: &mut UnboundedReceiver<LogMessage>) -> Vec<LogEvent> {
    match page(pages).await {
        LogMessage::Log { events, .. } => events,
        other => panic!("not a page: {other:?}"),
    }
}

fn kinds(events: &[LogEvent]) -> Vec<&str> {
    events.iter().map(|e| e.kind.as_str()).collect()
}

fn no_gap_no_repeat(events: &[LogEvent]) {
    for pair in events.windows(2) {
        assert_eq!(pair[1].seq, pair[0].seq + 1, "numbers follow each other");
    }
    let ids: HashSet<&str> = events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids.len(), events.len(), "no id comes twice");
}

/// 10,000 events from 50 sessions: no gap, no repeat, and a subscriber never
/// holds a number that a second connection cannot read yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_thousand_events_from_fifty_sessions_have_no_gap_and_no_repeat() {
    let dir = scratch("seq");
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    assert!(c.has_events().await.unwrap());
    let mut ids = Vec::new();
    for _ in 0..50 {
        ids.push(sleeper(&c, &dir).await);
    }
    let follower = connect(&dir).await;
    let (opened, mut pages) = follower.events_open(Some("seq"), Some(After::Seq(0))).await.unwrap();
    assert_eq!((opened.state.as_str(), opened.cursor), (OK, 0));
    let reader = connect(&dir).await;

    let mut makers = Vec::new();
    for chunk in ids.chunks(10) {
        let (chunk, dir) = (chunk.to_vec(), dir.clone());
        makers.push(tokio::spawn(async move {
            let c = connect(&dir).await;
            for _ in 0..100 {
                for id in &chunk {
                    wait_cycle(&c, id).await;
                }
            }
        }));
    }
    let total = 1 + 50 + 10_000;
    let mut got: Vec<LogEvent> = Vec::new();
    while got.len() < total {
        let events = events_of(&mut pages).await;
        assert!(events.len() <= skiff_core::events::PAGE);
        let last = events.last().unwrap().seq;
        // Published after the commit: another connection reads it at once.
        let head = reader.events_read(last.saturating_sub(1), Some(1), Vec::new()).await.unwrap().head;
        assert!(last <= head, "the subscriber holds {last}, the file's head is {head}");
        got.extend(events);
        follower.events_ack("seq", last).await.unwrap();
    }
    for m in makers {
        m.await.unwrap();
    }
    assert_eq!(got.len(), total);
    assert_eq!(got[0].seq, 1);
    assert_eq!(got[0].kind, DAEMON_STARTED);
    no_gap_no_repeat(&got);
    assert_eq!(got.iter().filter(|e| e.kind == SESSION_CREATED).count(), 50);
    for id in &ids {
        let of = |kind: &str| got.iter().filter(|e| e.kind == kind && e.session.as_deref() == Some(id)).count();
        assert_eq!((of(WAIT_BEGAN), of(WAIT_ENDED)), (100, 100));
    }
    assert!(got.iter().all(|e| e.log == opened.log && e.v == 1));
    assert_eq!(all(&reader).await, got);
}

/// A consumer that stops after an event and before its ACK gets that event
/// again, with the same id, and nothing before its cursor. A second open of
/// the name takes it over: the first connection is told, and its late ACK
/// moves nothing.
#[tokio::test]
async fn an_event_that_was_not_acknowledged_comes_again_and_a_second_open_takes_over() {
    let dir = scratch("replay");
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    let id = sleeper(&c, &dir).await;
    until_kind(&c, SESSION_CREATED, 1).await;
    let first = connect(&dir).await;
    let (opened, mut pages) = first.events_open(Some("w"), None).await.unwrap();
    // A new name starts at the head: nothing older comes.
    assert_eq!((opened.state.as_str(), opened.cursor), (OK, opened.head));
    c.needs_you(&id, CAUSE).await.unwrap();
    let began = events_of(&mut pages).await.remove(0);
    assert_eq!((began.kind.as_str(), began.seq), (WAIT_BEGAN, opened.cursor + 1));
    // It printed the event and stops before the ACK.
    drop(pages);
    drop(first);

    let second = connect(&dir).await;
    let (again, mut pages) = second.events_open(Some("w"), None).await.unwrap();
    assert_eq!(again.cursor, opened.cursor);
    assert_eq!(events_of(&mut pages).await, vec![began.clone()]);
    second.events_ack("w", began.seq).await.unwrap();

    let third = connect(&dir).await;
    let (taken, mut third_pages) = third.events_open(Some("w"), None).await.unwrap();
    assert_eq!(taken.cursor, began.seq);
    assert_eq!(page(&mut pages).await, LogMessage::LogClosed { sub: Some("w".into()) });
    c.unblock(&id).await.unwrap();
    let ended = events_of(&mut third_pages).await.remove(0);
    assert_eq!((ended.kind.as_str(), ended.seq), (WAIT_ENDED, began.seq + 1));
    // The replaced consumer's ACK comes late.
    assert!(second.events_ack("w", ended.seq).await.is_err());
    let status = c.events_status().await.unwrap().unwrap();
    let sub = status.subs.iter().find(|s| s.name == "w").unwrap();
    assert_eq!((sub.cursor, sub.lag, sub.held), (began.seq, 1, true));
}

/// A daemon killed after the queue, inside the transaction, and after the
/// commit before it publishes. Each time the file opens, holds no half
/// event, numbers on from the last committed event, and says so with one
/// `log.gap`.
#[tokio::test]
async fn a_daemon_killed_at_each_step_of_a_commit_leaves_a_whole_log_and_one_gap() {
    for (point, committed) in [("queue", false), ("tx", false), ("commit", true)] {
        let dir = scratch(&format!("kill-{point}"));
        let flag = dir.join("hold");
        let mut daemon = start(&dir, &[("SKIFF_EVENTS_HOLD", format!("{point}:{}", flag.display()))]).await;
        let c = connect(&dir).await;
        let id = sleeper(&c, &dir).await;
        let before = until_kind(&c, SESSION_CREATED, 1).await;
        std::fs::write(&flag, "").unwrap();
        c.needs_you(&id, CAUSE).await.unwrap();
        let held = flag.with_extension("held");
        let until = Instant::now() + Duration::from_secs(10);
        while !held.exists() {
            assert!(Instant::now() < until, "{point}: the writer did not reach the pause point");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // This test's own child, not yet reaped: the kill can reach no other process.
        daemon.child.kill().unwrap();
        daemon.child.wait().unwrap();
        std::mem::forget(daemon);
        std::fs::remove_file(&flag).unwrap();
        let _ = std::fs::remove_file(dir.join("skiffd.sock"));

        let _daemon = start(&dir, &[]).await;
        let c = connect(&dir).await;
        let after = until_kind(&c, DAEMON_STARTED, 2).await;
        no_gap_no_repeat(&after);
        let kept = before.len() + usize::from(committed);
        assert_eq!(&after[..before.len()], &before[..], "{point}");
        assert_eq!(after.iter().filter(|e| e.kind == WAIT_BEGAN).count(), usize::from(committed), "{point}");
        // The gap, this start, and the session the restore brought back.
        assert_eq!(kinds(&after[kept..kept + 2]), [LOG_GAP, DAEMON_STARTED], "{point}");
        assert_eq!(after[kept].data["reason"], "unclean_stop");
        assert_eq!(after.iter().filter(|e| e.kind == LOG_GAP).count(), 1, "{point}");
        assert_eq!(after[kept + 1].data["clean"], false);
    }
}

/// A cursor that names no event of this log gets `reset`: the file was
/// deleted under a stopped daemon, or the event under the number is another.
#[tokio::test]
async fn a_cursor_of_another_log_or_another_event_is_reset() {
    let dir = scratch("reset");
    let daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    let id = sleeper(&c, &dir).await;
    wait_cycle(&c, &id).await;
    let old = until_kind(&c, WAIT_ENDED, 1).await;
    let last = old.last().unwrap().clone();
    let kept = |log: &str, seq: u64, id: &str| Some(After::Kept { log: log.into(), seq, id: Some(id.into()) });
    // The consumer's own cursor, with the right event: it follows on.
    let (o, _) = c.events_open(None, kept(&last.log, last.seq, &last.id)).await.unwrap();
    assert_eq!((o.state.as_str(), o.cursor), (OK, last.seq));
    // Another event under that number.
    let (o, _) = c.events_open(None, kept(&last.log, last.seq, "another")).await.unwrap();
    assert_eq!((o.state.as_str(), o.cursor), (RESET, o.head));
    // A number above the head.
    let (o, _) = c.events_open(Some("r"), Some(After::Seq(last.seq + 50))).await.unwrap();
    assert_eq!((o.state.as_str(), o.cursor), (RESET, o.head));
    c.kill(&id).await.unwrap();
    drop(c);
    stop(daemon);

    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.join(format!("events.db{ext}")));
    }
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    let (o, _) = c.events_open(None, kept(&last.log, last.seq, &last.id)).await.unwrap();
    assert_eq!(o.state, RESET);
    assert_ne!(o.log, last.log);
    assert_eq!(o.cursor, o.head);
    let (o, _) = c.events_open(Some("r"), Some(After::Seq(last.seq))).await.unwrap();
    assert_eq!(o.state, RESET);
}

/// A reload with events on their way loses none. The log is the same one,
/// its numbers go on, and `daemon.reloaded` is the next event a consumer
/// that comes back reads.
#[tokio::test]
async fn a_reload_loses_no_event_and_the_log_goes_on() {
    let dir = scratch("reload");
    let mut daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    let id = sleeper(&c, &dir).await;
    until_kind(&c, SESSION_CREATED, 1).await;
    let follower = connect(&dir).await;
    let (opened, mut pages) = follower.events_open(Some("w"), None).await.unwrap();
    for _ in 0..20 {
        wait_cycle(&c, &id).await;
    }
    // On the connection that carried the requests: the reload comes after them.
    c.reload(None).await.unwrap();
    let mut seen = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), pages.recv()).await.unwrap() {
            Some(LogMessage::Log { events, .. }) => seen.extend(events),
            Some(LogMessage::LogClosed { .. }) | None => break,
        }
    }
    if let Some(last) = seen.last() {
        // The reload closed the connection: the ACK may not arrive.
        let _ = follower.events_ack("w", last.seq).await;
    }

    let c = connect(&dir).await;
    assert_eq!(c.list_sessions().await.unwrap().iter().map(|s| s.id.clone()).collect::<Vec<_>>(), [id.clone()]);
    let after = until_kind(&c, DAEMON_RELOADED, 1).await;
    no_gap_no_repeat(&after);
    assert!(after.iter().all(|e| e.log == opened.log));
    assert_eq!(after.iter().filter(|e| e.kind == WAIT_BEGAN).count(), 20);
    assert_eq!(after.iter().filter(|e| e.kind == WAIT_ENDED).count(), 20);
    assert_eq!(after.iter().filter(|e| e.kind == LOG_GAP).count(), 0);
    let reloaded = after.iter().position(|e| e.kind == DAEMON_RELOADED).unwrap();
    assert_eq!(after[reloaded - 1].kind, WAIT_ENDED);
    assert_eq!(after[reloaded].data["clean"], true);
    // The consumer comes back under its name. It reads on from its cursor:
    // what it had not acknowledged, then the reload, with nothing left out.
    let (again, mut pages) = c.events_open(Some("w"), None).await.unwrap();
    assert_eq!(again.state, OK);
    let mut next = Vec::new();
    while !next.iter().any(|e: &LogEvent| e.kind == DAEMON_RELOADED) {
        next.extend(events_of(&mut pages).await);
    }
    assert_eq!(next[0].seq, again.cursor + 1);
    assert_eq!(next, after[again.cursor as usize..again.cursor as usize + next.len()]);
    assert!(seen.iter().all(|e| e.seq <= after[reloaded - 1].seq));
    // The reload kept the pid: the child handle still names the daemon.
    assert!(daemon.child.try_wait().unwrap().is_none());
}

/// The file at start. A newer schema: left alone, byte for byte, and no
/// `events@1`. A file that cannot be opened: degraded, tried again, and the
/// first write is a gap. A damaged file: moved aside, and a new log.
/// Sessions work in each case.
#[tokio::test]
async fn the_file_at_start_newer_unopenable_and_damaged() {
    // A newer schema.
    let dir = scratch("newer");
    stop(start(&dir, &[]).await);
    let db = dir.join("events.db");
    rusqlite::Connection::open(&db).unwrap().execute_batch("PRAGMA user_version = 99;").unwrap();
    let before = std::fs::read(&db).unwrap();
    let daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    assert!(!c.has_events().await.unwrap());
    let status = c.events_status().await.unwrap().unwrap();
    assert_eq!(status.state, OFF);
    assert!(c.events_open(Some("w"), None).await.is_err());
    let id = sleeper(&c, &dir).await;
    c.kill(&id).await.unwrap();
    drop(c);
    stop(daemon);
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert!(!dir.join("events.db-wal").exists());
    let _ = std::fs::remove_dir_all(&dir);

    // Cannot be opened now: a folder is in its place.
    let dir = scratch("cannot");
    let db = dir.join("events.db");
    std::fs::create_dir(&db).unwrap();
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    assert!(c.has_events().await.unwrap());
    let status = c.events_status().await.unwrap().unwrap();
    assert_eq!(status.state, DEGRADED);
    assert!(status.failure.as_ref().is_some_and(|f| f.recovered_at.is_none()));
    let id = sleeper(&c, &dir).await;
    wait_cycle(&c, &id).await;
    std::fs::remove_dir(&db).unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while c.events_status().await.unwrap().unwrap().state != OK {
        assert!(Instant::now() < until, "the log did not open again");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let events = until_kind(&c, DAEMON_STARTED, 1).await;
    assert_eq!(kinds(&events[..2]), [LOG_GAP, DAEMON_STARTED]);
    // The session's start and its wait were not recorded, and the gap says how many.
    assert_eq!((events[0].data["reason"].as_str(), events[0].data["lost"].as_u64()), (Some("disk"), Some(3)));
    let failure = c.events_status().await.unwrap().unwrap().failure.unwrap();
    assert!(failure.recovered_at.is_some());
    assert_eq!(failure.lost, 3);

    // Damaged, and proved so.
    let dir = scratch("damaged");
    let db = dir.join("events.db");
    std::fs::write(&db, [7u8; 8192]).unwrap();
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    let status = c.events_status().await.unwrap().unwrap();
    assert_eq!(status.state, OK);
    assert!(status.failure.is_some_and(|f| f.what.contains("damaged") && f.recovered_at.is_some()));
    let aside: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("events.db.bad-")).collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(std::fs::read(dir.join(&aside[0])).unwrap(), [7u8; 8192]);
    assert_eq!(kinds(&until_kind(&c, DAEMON_STARTED, 1).await), [DAEMON_STARTED]);
}

/// The `skiff` beside skiffd. `cargo test -p skiffd` alone does not build it.
fn cli(bin: &Path) -> Option<PathBuf> {
    let cli = bin.with_file_name("skiff");
    if !cli.is_file() {
        eprintln!("not run: no {} (build skiff-cli first)", cli.display());
        return None;
    }
    Some(cli)
}

fn skiff(cli: &Path, dir: &Path, args: &[&str]) -> (i32, String) {
    let mut cmd = Command::new(cli);
    private(&mut cmd, dir);
    let out = cmd.env_remove("SKIFF_SESSION").args(args).stdin(Stdio::null()).output().unwrap();
    (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// Health fails while the socket answers: with the writer held inside a
/// commit, `events_status` says `degraded` within 2 s, `skiff status` exits
/// 3, and the sessions are listed as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_writer_held_in_a_commit_is_degraded_and_the_daemon_answers() {
    let Some(cli) = cli(&this()) else { return };
    let dir = scratch("held");
    let flag = dir.join("hold");
    let _daemon = start(&dir, &[("SKIFF_EVENTS_HOLD", format!("tx:{}", flag.display()))]).await;
    let c = connect(&dir).await;
    let id = sleeper(&c, &dir).await;
    until_kind(&c, SESSION_CREATED, 1).await;
    let (code, text) = skiff(&cli, &dir, &["status"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("\nevents    ok   seq 2   oldest 1"), "{text}");

    std::fs::write(&flag, "").unwrap();
    c.needs_you(&id, CAUSE).await.unwrap();
    while !flag.with_extension("held").exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let asked = Instant::now();
    let status = c.events_status().await.unwrap().unwrap();
    let took = asked.elapsed();
    assert_eq!(status.state, DEGRADED);
    assert_eq!(status.why.as_deref(), Some("the writer did not answer in 2 s"));
    assert!(took >= Duration::from_millis(1900) && took < Duration::from_millis(2600), "{took:?}");
    let (cli2, dir2) = (cli.clone(), dir.clone());
    let (code, text) = tokio::task::spawn_blocking(move || skiff(&cli2, &dir2, &["status"])).await.unwrap();
    assert_eq!(code, 3, "{text}");
    assert!(text.contains("events    degraded: the writer did not answer in 2 s"), "{text}");
    let (cli2, dir2) = (cli.clone(), dir.clone());
    let (code, text) = tokio::task::spawn_blocking(move || skiff(&cli2, &dir2, &["ls"])).await.unwrap();
    assert_eq!(code, 0, "{text}");
    assert_eq!(c.list_sessions().await.unwrap().len(), 1);

    std::fs::remove_file(&flag).unwrap();
    let events = until_kind(&c, WAIT_BEGAN, 1).await;
    no_gap_no_repeat(&events);
    assert_eq!(c.events_status().await.unwrap().unwrap().state, OK);
}

/// The released 2.3.3 build, from `scripts/released-bin.sh`, named by
/// `SKIFF_RELEASED`. Its version is asserted first.
fn released() -> Option<PathBuf> {
    let Some(dir) = std::env::var_os("SKIFF_RELEASED").map(PathBuf::from) else {
        eprintln!("not run: SKIFF_RELEASED is not set. Run: SKIFF_RELEASED=$(scripts/released-bin.sh) cargo test -p skiffd --test event_log");
        return None;
    };
    let said = Command::new(dir.join("skiff")).arg("--version").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&said.stdout).trim(), "skiff 2.3.3");
    let said = Command::new(dir.join("skiffd")).arg("--version").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&said.stdout).trim(), "skiffd 0.6.60");
    Some(dir)
}

/// The 2.3.3 `skiff` against this skiffd works as before. This `skiff`
/// against the 2.3.3 skiffd says what to do for `--sub`, and prints its
/// status with no `events` line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_skiff_and_an_older_skiffd_work_as_before() {
    let (Some(old), Some(cli)) = (released(), cli(&this())) else { return };
    // The old skiff, this skiffd.
    let dir = scratch("old-cli");
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    let id = sleeper(&c, &dir).await;
    let (code, text) = skiff(&old.join("skiff"), &dir, &["status"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("skiffd    0.6.6") && !text.contains("events"), "{text}");
    let (code, text) = skiff(&old.join("skiff"), &dir, &["ls", "--json"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(&id), "{text}");
    // Its `skiff events` hears the broadcast, with a log message on the same connection.
    let follower = connect(&dir).await;
    let (_, mut pages) = follower.events_open(Some("w"), None).await.unwrap();
    let mut cmd = Command::new(old.join("skiff"));
    private(&mut cmd, &dir);
    let heard = cmd.args(["events", "--until", "waiting", "--timeout", "10", &id]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    c.needs_you(&id, CAUSE).await.unwrap();
    let out = tokio::task::spawn_blocking(move || heard.wait_with_output().unwrap()).await.unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("waiting"));
    let mut logged = Vec::new();
    while !logged.iter().any(|e: &LogEvent| e.kind == WAIT_BEGAN) {
        logged.extend(events_of(&mut pages).await);
    }

    // This skiff, the old skiffd.
    let dir = scratch("old-daemon");
    let _daemon = start_bin(&dir, &old.join("skiffd"), &[]).await;
    let c = connect(&dir).await;
    assert!(!c.has_events().await.unwrap());
    assert!(c.events_status().await.unwrap().is_none());
    let (code, text) = skiff(&cli, &dir, &["events", "--sub", "w"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("this skiffd keeps no event log. Run skiff daemon reload."), "{text}");
    let (code, text) = skiff(&cli, &dir, &["status"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("skiffd    0.6.60") && !text.contains("events"), "{text}");
    assert!(!dir.join("events.db").exists());
}

/// A reload from the released 2.3.3 skiffd onto this build adopts every
/// session and makes the log.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reload_from_the_released_skiffd_adopts_every_session_and_makes_the_log() {
    let Some(old) = released() else { return };
    let dir = scratch("old-reload");
    let _daemon = start_bin(&dir, &old.join("skiffd"), &[]).await;
    let c = connect(&dir).await;
    let mut ids = vec![sleeper(&c, &dir).await, sleeper(&c, &dir).await, sleeper(&c, &dir).await];
    ids.sort();
    let pids: Vec<Option<u32>> = c.list_sessions().await.unwrap().iter().map(|s| s.pid).collect();
    c.reload(Some(this())).await.unwrap();
    let c = connect(&dir).await;
    let info = c.daemon_info().await.unwrap();
    assert_eq!(info.version, skiff_core::VERSION);
    assert!(info.features.iter().any(|f| f == FEATURE));
    let list = c.list_sessions().await.unwrap();
    let mut now: Vec<String> = list.iter().map(|s| s.id.clone()).collect();
    now.sort();
    assert_eq!(now, ids);
    assert_eq!(list.iter().map(|s| s.pid).collect::<Vec<_>>(), pids);
    let events = until_kind(&c, DAEMON_RELOADED, 1).await;
    assert_eq!(kinds(&events), [DAEMON_RELOADED]);
    wait_cycle(&c, &ids[0]).await;
    assert_eq!(kinds(&until_kind(&c, WAIT_ENDED, 1).await), [DAEMON_RELOADED, WAIT_BEGAN, WAIT_ENDED]);
}

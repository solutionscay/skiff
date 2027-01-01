//! skiffd keeps the watcher running (#320). `skiff watch` tells each Skipper
//! what its task panes did. A watcher that ended while a Skipper ran stayed
//! ended until the app or skiff-host looked again; with neither, for good.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use skiff_client::{skipper::{start_watch, watch_status}, Client, Coordinator};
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

/// The supervisor checks every five seconds. A restart can take two
/// ticks plus the time to spawn the CLI and write its build and pid.
async fn holder(socket: &Path, previous: Option<u32>) -> u32 {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let lock = watch_status(socket).unwrap();
        if let Some(h) = &lock.holder {
            if Some(h.pid) != previous && h.socket == socket.to_string_lossy() {
                return h.pid;
            }
        }
        if Instant::now() >= until {
            let log = std::fs::read_to_string(socket.with_extension("watch.log")).unwrap_or_default();
            panic!("no new watcher after {previous:?}: {lock:?}\n{log}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A private daemon in `dir`, with its watcher supervised.
async fn start(dir: &Path) -> (Daemon, Client) {
    let socket = dir.join("skiffd.sock");
    // Keep the private daemon and its children independent of the
    // desktop's user bus and systemd scope startup.
    let child = Command::new(env!("CARGO_BIN_EXE_skiffd"))
        .env("XDG_RUNTIME_DIR", dir)
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env("SKIFF_SOCKET", &socket)
        .env("SKIFF_STATE", dir.join("workspace.json"))
        .env("SKIFF_CONFIG", dir.join("projects.toml"))
        .env("SKIFF_LEDGER", dir.join("ledger.db"))
        .env("SKIFF_SHELL_ENV", "0")
        .env("SKIFF_SCHEDULES", "0")
        .env_remove("SKIFF_WATCHER")
        .env_remove("SKIFF_SESSION")
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let daemon = Daemon { child, dir: dir.to_path_buf() };
    for _ in 0..200 {
        if let Ok(c) = Client::connect(&socket).await {
            return (daemon, c);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("skiffd did not start");
}

/// The `skiff` beside skiffd, which is the watcher. `cargo test -p skiffd`
/// alone does not build it.
fn cli() -> Option<PathBuf> {
    let cli = Path::new(env!("CARGO_BIN_EXE_skiffd")).with_file_name("skiff");
    if !cli.is_file() {
        eprintln!("not run: no {} (build skiff-cli first)", cli.display());
        return None;
    }
    Some(cli)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("skiff-watcher-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn skiffd_starts_the_watcher_again_and_never_a_second_one() {
    let Some(cli) = cli() else { return };
    let dir = scratch("supervised");
    let socket = dir.join("skiffd.sock");
    let (_daemon, c) = start(&dir).await;

    // No Skipper: no watcher.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(!watch_status(&socket).unwrap().held, "a watcher runs with no Skipper");

    let spec = SessionSpec { command: Some("sleep".into()), args: vec!["600".into()], cwd: Some(dir.clone()), ..Default::default() };
    let agent = c.coordinator(Coordinator { spec: Some(spec), ..Default::default() }).await.unwrap().unwrap().session;
    let first = holder(&socket, None).await;
    // The app's own start finds the lock held and starts nothing.
    assert!(!start_watch(&socket, &cli, &agent.id, false).unwrap(), "a second watcher started");

    // The test's own watcher, of its private socket.
    // SAFETY: a signal to one process, by the pid the lock file of this test names.
    assert_eq!(unsafe { libc::kill(first as i32, libc::SIGKILL) }, 0);
    let second = holder(&socket, Some(first)).await;
    assert_ne!(first, second);
    assert!(!start_watch(&socket, &cli, &agent.id, false).unwrap(), "a second watcher started");

    // The Skipper ends: the watcher ends by itself, and none starts.
    c.kill(&agent.id).await.unwrap();
    for _ in 0..100 {
        if !watch_status(&socket).unwrap().held {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!watch_status(&socket).unwrap().held, "the watcher runs with no Skipper");
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(!watch_status(&socket).unwrap().held, "skiffd started a watcher with no Skipper");
}

/// A program that takes text as an agent does: each line is a turn. It
/// prints for a while (`work N`: N seconds, else 1), then it is quiet. It
/// keeps each line it took in the file `argv[1]`.
const AGENT: &str = r#"
import os, signal, sys, time
# In front as its own process group, as an agent the shell started with job
# control is: skiffd names the program in front by the group's leader.
signal.signal(signal.SIGTTOU, signal.SIG_IGN)
os.setpgid(0, 0)
os.tcsetpgrp(0, os.getpgrp())
print("ready", flush=True)
for line in sys.stdin:
    with open(sys.argv[1], "a") as f:
        f.write(line)
    words = line.split()
    secs = float(words[1]) if len(words) > 1 and words[0] == "work" else 1.0
    end = time.time() + secs
    while time.time() < end:
        print("working", flush=True)
        time.sleep(0.2)
    print("done", flush=True)
"#;

/// A held subscription alone does not prove that the new watcher has
/// read the ledger. A session event wakes a step, which it then acknowledges.
async fn watcher_step(c: &Client, dir: &Path) {
    let probe = c.create_session(SessionSpec {
        command: Some("/bin/sleep".into()),
        args: vec!["60".into()],
        cwd: Some(dir.to_path_buf()),
        ..Default::default()
    }).await.unwrap();
    caught_up(c, Some((&probe.id, skiff_core::events::SESSION_CREATED))).await;
    c.kill(&probe.id).await.unwrap();
    caught_up(c, Some((&probe.id, skiff_core::events::SESSION_REMOVED))).await;
}

async fn caught_up(c: &Client, probe: Option<(&str, &str)>) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let log = c.events_status().await.unwrap().unwrap();
        let sub = log.subs.iter().find(|s| s.name == "watcher").cloned();
        if let Some(sub) = sub.as_ref().filter(|s| s.held && s.lag == 0) {
            let Some((id, kind)) = probe else { return };
            let page = c.events_read(0, None, Vec::new()).await.unwrap();
            if page.events.iter().any(|e| e.kind == kind && e.session.as_deref() == Some(id) && e.seq <= sub.cursor) {
                return;
            }
        }
        assert!(Instant::now() < until, "watcher did not catch up: {sub:?}, probe {probe:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

struct Fleet {
    cli: PathBuf,
    dir: PathBuf,
    skipper: String,
}

impl Fleet {
    /// Runs `skiff ARGS` as the Skipper's own session does.
    fn skiff(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(&self.cli)
            .args(args)
            .env("SKIFF_SOCKET", self.dir.join("skiffd.sock"))
            .env("SKIFF_STATE", self.dir.join("workspace.json"))
            .env("SKIFF_CONFIG", self.dir.join("projects.toml"))
            .env("SKIFF_LEDGER", self.dir.join("ledger.db"))
            .env("SKIFF_SESSION", &self.skipper)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    async fn completed_notice(&self, c: &Client, worker: &str, turn: u64) -> String {
        let lines = self.until("the notice of the worker's turn", Duration::from_secs(30), |l| !notices(l).is_empty()).await;
        assert!(lines[0].starts_with("[watch] pane worker ") && lines[0].contains(" is idle."), "{lines:?}");
        let id = lines[0].rsplit_once("(notice ").unwrap().1.trim_end_matches(')').to_string();
        // Reading the inbox itself marks queued notices delivered. First
        // verify that the watcher settled this worker's completed turn.
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let s = c.list_sessions().await.unwrap().into_iter().find(|s| s.id == worker).unwrap();
            let key = format!("turn:{worker}:{}:{}", s.generation().unwrap(), s.turn.seq);
            let delivered: bool = skiff_client::ledger::open_read(&self.dir.join("ledger.db")).unwrap().query_row(
                "SELECT EXISTS(SELECT 1 FROM outbox WHERE id = ?1 AND key = ?2 AND delivered_at IS NOT NULL AND processed_at IS NULL)",
                rusqlite::params![id, key], |r| r.get(0),
            ).unwrap();
            if s.turn.seq > turn && delivered {
                break;
            }
            assert!(Instant::now() < until, "notice {id} did not settle for {key}: {}", self.watch_log());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(notices(&self.took()).len(), 1);
        id
    }

    /// The worker has read the task and the daemon sees it working.
    async fn working(&self, c: &Client, worker: &str, task: &str) {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let took = std::fs::read_to_string(self.dir.join("worker.log")).unwrap_or_default();
            if took.lines().any(|line| line.contains(task)) && c.list_sessions().await.unwrap().iter()
                .any(|s| s.id == worker && s.state == skiff_core::session::SessionState::Working)
            {
                return;
            }
            assert!(Instant::now() < until, "worker did not start {task}: {took}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The lines the Skipper's program took.
    fn took(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("skipper.log")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    /// Waits until `ok` holds for the lines the Skipper took.
    async fn until(&self, what: &str, wait: Duration, ok: impl Fn(&[String]) -> bool) -> Vec<String> {
        let until = Instant::now() + wait;
        loop {
            let lines = self.took();
            if ok(&lines) {
                return lines;
            }
            if Instant::now() >= until {
                let (_, status) = self.skiff(&["status"]);
                panic!("{what}: not in {wait:?}. The Skipper took {lines:?}\n{status}\n{}", self.watch_log());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    fn watch_log(&self) -> String {
        std::fs::read_to_string(self.dir.join("skiffd.watch.log")).unwrap_or_default()
    }
}

async fn agent(c: &Client, dir: &Path, name: &str, coordinator: bool) -> String {
    let spec = SessionSpec {
        name: Some(name.into()),
        command: Some("python3".into()),
        args: vec!["-u".into(), dir.join("agent.py").display().to_string(), dir.join(format!("{name}.log")).display().to_string()],
        cwd: Some(dir.to_path_buf()),
        ..Default::default()
    };
    if coordinator {
        c.coordinator(Coordinator { spec: Some(spec), ..Default::default() }).await.unwrap().unwrap().session.id
    } else {
        c.create_session(spec).await.unwrap().id
    }
}

async fn agents_ready(c: &Client) {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let all = c.list_sessions().await.unwrap();
        if all.len() == 2 && all.iter().all(|s| s.state == skiff_core::session::SessionState::Idle
            && s.foreground_program.as_deref().is_some_and(|p| p.to_lowercase().contains("python"))) {
            return;
        }
        assert!(Instant::now() < until, "the two agents did not become idle");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn notices(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|l| l.contains("(notice ")).collect()
}

/// The notices of stage 2 on a real daemon (#320): a worker ends its turn
/// while the Skipper is idle; the person's draft holds a notice and `skiff
/// inbox` still gives it; a killed watcher tells nothing twice; a worker
/// killed in its turn gives one notice.
#[tokio::test]
async fn a_notice_reaches_the_skipper_by_message_and_by_inbox() {
    let Some(cli) = cli() else { return };
    let dir = scratch("notices");
    std::fs::write(dir.join("agent.py"), AGENT).unwrap();
    let socket = dir.join("skiffd.sock");
    let (_daemon, c) = start(&dir).await;
    let skipper = agent(&c, &dir, "skipper", true).await;
    let worker = agent(&c, &dir, "worker", false).await;
    let f = Fleet { cli, dir: dir.clone(), skipper: skipper.clone() };
    holder(&socket, None).await;
    // Both programs are in front and quiet.
    agents_ready(&c).await;
    assert_eq!(f.skiff(&["inbox"]), (0, "no open notices\n".into()));

    // A worker finishes while the Skipper is idle.
    let turn = c.list_sessions().await.unwrap().into_iter().find(|s| s.id == worker).unwrap().turn.seq;
    let (code, out) = f.skiff(&["ledger", "add", "--pane", &worker, "--project", "p", "--task", "work 2", "--send", "--enter"]);
    assert_eq!(code, 0, "{out}");
    let id = f.completed_notice(&c, &worker, turn).await;
    // Delivered and not processed: the inbox still shows it, and so does status.
    let (code, out) = f.skiff(&["inbox"]);
    assert!(code == 0 && out.starts_with(&format!("notice {id}: pane worker ")), "{out}");
    let (_, status) = f.skiff(&["status"]);
    assert!(status.contains("1 delivered, not processed"), "{status}");
    // The watcher's wake is the event log (#317): it holds the subscription
    // and has acknowledged every event its steps read.
    caught_up(&c, None).await;
    let (_, status) = f.skiff(&["status"]);
    assert!(status.lines().any(|l| l.starts_with("watcher   runs") && l.contains("   lag ")), "{status}");

    // The watcher is killed: skiffd starts it again, and it tells nothing twice.
    let first = watch_status(&socket).unwrap().holder.unwrap().pid;
    let before = f.took();
    // SAFETY: a signal to one process, by the pid the lock file of this test names.
    assert_eq!(unsafe { libc::kill(first as i32, libc::SIGKILL) }, 0);
    holder(&socket, Some(first)).await;
    watcher_step(&c, &dir).await;
    assert_eq!(f.took(), before, "the new watcher told a notice again\n{}", f.watch_log());

    // The Skipper acts: the ack is its word, and the inbox is empty.
    assert_eq!(f.skiff(&["inbox", "ack", &id]).0, 0);
    assert_eq!(f.skiff(&["inbox"]), (0, "no open notices\n".into()));
    let (code, out) = f.skiff(&["inbox", "ack", &id]);
    assert!(code == 1 && out.contains("no open notice of yours"), "{out}");

    // The person has a draft in the Skipper's pane: the next notice is held.
    c.write(&skipper, b"dra".to_vec(), skiff_core::protocol::InputOrigin::Terminal).await.unwrap();
    let (code, out) = f.skiff(&["ledger", "add", "--pane", &worker, "--project", "p", "--task", "work 1", "--send", "--enter", "--replace"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = f.skiff(&["inbox", "--wait", "30"]);
    assert!(code == 0 && out.contains("pane worker ") && out.contains(" is idle."), "{code} {out}");
    assert_eq!(f.took(), before, "typed over the draft");
    let id = out.lines().next().unwrap().strip_prefix("notice ").unwrap().split(':').next().unwrap().to_string();
    assert_eq!(f.skiff(&["inbox", "ack", &id]).0, 0);

    // The next notice is held too. The person erases the draft and starts
    // no turn: the notice goes in.
    let (code, out) = f.skiff(&["ledger", "add", "--pane", &worker, "--project", "p", "--task", "work 1", "--send", "--enter", "--replace"]);
    assert_eq!(code, 0, "{out}");
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let (_, status) = f.skiff(&["status"]);
        if status.contains("1 queued") {
            break;
        }
        assert!(Instant::now() < until, "the notice is not queued: {status}\n{}", f.watch_log());
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert_eq!(f.took(), before, "typed over the draft");
    c.write(&skipper, vec![0x7f; 3], skiff_core::protocol::InputOrigin::Terminal).await.unwrap();
    let erased = Instant::now();
    let lines = f.until("the held notice after the draft is erased", Duration::from_secs(15), |l| l.len() > before.len()).await;
    eprintln!("the held notice went in {:?} after the draft was erased", erased.elapsed());
    assert!(lines.last().unwrap().contains("pane worker "), "{lines:?}");
    let before = lines;

    // A worker killed in its turn: its task is done, unobserved, and one notice says so.
    let (code, out) = f.skiff(&["ledger", "add", "--pane", &worker, "--project", "p", "--task", "work 60", "--send", "--enter", "--replace"]);
    assert_eq!(code, 0, "{out}");
    let uid = out.lines().find_map(|l| l.strip_prefix("uid ")).unwrap().to_string();
    f.working(&c, &worker, "work 60").await;
    c.kill(&worker).await.unwrap();
    let (code, told) = f.skiff(&["inbox", "--wait", "30"]);
    assert!(code == 0 && told.lines().filter(|l| l.contains(&uid)).count() == 1, "{code} {told}\n{}", f.watch_log());
    // Later watcher steps tell nothing more. The notice of the worker's last
    // turn is gone with its pane, with no ack: its fact is no longer true.
    watcher_step(&c, &dir).await;
    assert_eq!(f.skiff(&["inbox"]), (0, "no open notices\n".into()));
    let (_, show) = f.skiff(&["ledger", "show", &uid]);
    assert!(show.contains("unobserved"), "{show}");
    assert_eq!(f.took(), before, "typed over the draft");

    c.kill(&skipper).await.unwrap();
    for _ in 0..100 {
        if !watch_status(&socket).unwrap().held {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A Skipper that starts again gets its notices again and one recovery
/// notice (#320). skiffd stops and starts: each session comes back as a new
/// generation, and what the Skipper knew is gone. A watcher that starts
/// again in the same generation adds nothing, and a second restart leaves
/// one recovery notice.
#[tokio::test]
async fn a_skipper_that_starts_again_gets_one_recovery_notice() {
    let Some(cli) = cli() else { return };
    let dir = scratch("recovery");
    std::fs::write(dir.join("agent.py"), AGENT).unwrap();
    let socket = dir.join("skiffd.sock");
    let (mut daemon, c) = start(&dir).await;
    let skipper = agent(&c, &dir, "skipper", true).await;
    let worker = agent(&c, &dir, "worker", false).await;
    let f = Fleet { cli, dir: dir.clone(), skipper: skipper.clone() };
    holder(&socket, None).await;
    agents_ready(&c).await;
    // A first start with no open work tells nothing.
    watcher_step(&c, &dir).await;
    assert_eq!(f.skiff(&["inbox"]), (0, "no open notices\n".into()));
    // One task ends and its notice is delivered; one more is in its turn.
    let turn = c.list_sessions().await.unwrap().into_iter().find(|s| s.id == worker).unwrap().turn.seq;
    let (code, out) = f.skiff(&["ledger", "add", "--pane", &worker, "--project", "p", "--task", "work 1", "--send", "--enter"]);
    assert_eq!(code, 0, "{out}");
    f.completed_notice(&c, &worker, turn).await;
    let (code, out) = f.skiff(&["ledger", "add", "--pane", &worker, "--project", "p", "--task", "work 600", "--send", "--enter", "--replace"]);
    assert_eq!(code, 0, "{out}");
    let uid = out.lines().find_map(|l| l.strip_prefix("uid ")).unwrap().to_string();
    // The worker is in its turn.
    f.working(&c, &worker, "work 600").await;

    for round in 1..=2 {
        // skiffd stops and starts. The watcher waits for it, or skiffd
        // starts a new one.
        c.shutdown().await.ok();
        assert!(common::stop(&mut daemon.child, &dir));
        let (next, c2) = start(&dir).await;
        // The old handle's child has exited; the new one owns the folder.
        std::mem::forget(std::mem::replace(&mut daemon, next));
        let pid = holder(&socket, None).await;
        let recovery = |out: &str| out.lines().filter(|l| l.contains("This session started again")).map(str::to_string).collect::<Vec<_>>();
        let until = Instant::now() + Duration::from_secs(20);
        let told = loop {
            let (_, out) = f.skiff(&["inbox"]);
            if !recovery(&out).is_empty() {
                break out;
            }
            assert!(Instant::now() < until, "round {round}: no recovery notice: {out}\n{}", f.watch_log());
            tokio::time::sleep(Duration::from_millis(500)).await;
        };
        let line = &recovery(&told)[0];
        assert!(line.contains(&format!("task {uid} is sent")), "round {round}: {told}");
        // A watcher that starts again in this generation adds nothing.
        // SAFETY: a signal to one process, by the pid the lock file of this test names.
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
        holder(&socket, Some(pid)).await;
        watcher_step(&c2, &dir).await;
        let (_, out) = f.skiff(&["inbox"]);
        assert_eq!(recovery(&out).len(), 1, "round {round}: {out}");
        // No task was sent again: the worker took its two tasks, once each.
        let took = std::fs::read_to_string(dir.join("worker.log")).unwrap();
        assert_eq!(took.lines().filter(|l| l.contains("work 600")).count(), 1, "round {round}: {took}");
    }
    let c = Client::connect(&socket).await.unwrap();
    c.kill(&skipper).await.unwrap();
    for _ in 0..100 {
        if !watch_status(&socket).unwrap().held {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn ledger_flush_ends_only_exclusive_task_panes() {
    use skiff_core::group::{Group, Layout};

    let Some(cli) = cli() else { return };
    let dir = scratch("flush");
    let (_daemon, c) = start(&dir).await;
    let spec = || SessionSpec {
        command: Some("/bin/sleep".into()),
        args: vec!["60".into()],
        cwd: Some(dir.clone()),
        ..Default::default()
    };
    let worker = c.create_session(spec()).await.unwrap().id;
    let shared = c.create_session(spec()).await.unwrap().id;
    let skipper = c.create_session(SessionSpec { skipper: Some("web".into()), ..spec() }).await.unwrap().id;
    let group = c.save_group(Group {
        id: String::new(), name: "work".into(), layout: Layout::Pane { session: worker.clone() }, focus: None, cwd: None,
    }).await.unwrap();
    let f = Fleet { cli, dir: dir.clone(), skipper: String::new() };
    let add = |id: &str, state: &str| {
        let (code, out) = f.skiff(&["ledger", "--person", "add", "--pane", id, "--task", "work", "--state", state]);
        assert_eq!(code, 0, "{out}");
        out.lines().find_map(|l| l.strip_prefix("uid ")).unwrap().to_string()
    };
    let a = add(&worker, "done");
    let b = add(&skipper, "done");
    let d = add(&shared, "done");
    let other = add(&shared, "sent");
    let (code, out) = f.skiff(&["ledger", "--person", "close", &a, &b, &d, "--flush", "--json"]);
    assert_eq!(code, 0, "{out}");
    let result: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["removed"], 3);
    let panes = result["panes"].as_array().unwrap();
    assert_eq!(panes.len(), 3);
    let pane = |id: &str| panes.iter().find(|p| p["pane"] == id).unwrap();
    assert_eq!(pane(&worker)["action"], "ended");
    assert!(pane(&skipper)["reason"].as_str().unwrap().contains("Skipper"));
    assert!(pane(&shared)["reason"].as_str().unwrap().contains(&other));
    let all = c.list_sessions().await.unwrap();
    assert!(!all.iter().any(|s| s.id == worker));
    assert!(all.iter().any(|s| s.id == skipper));
    assert!(all.iter().any(|s| s.id == shared));
    assert!(!c.list_groups().await.unwrap().iter().any(|g| g.id == group.id));
}

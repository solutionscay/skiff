//! The ledger's journal and its ingest (#319), on a private daemon: each
//! change of a task is one journal row with both images, written with the
//! change or not at all; skiffd makes one `task.changed` event of each row,
//! in order and one time, also after a kill; a ledger put back from a copy
//! is a gap; and the released `skiff` writes the same file.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use rusqlite::Connection;
use serde_json::Value;
use skiff_client::Client;
use skiff_core::{
    events::{LogEvent, LOG_GAP, TASK_CHANGED},
    session::SessionSpec,
};

mod common;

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
    let dir = std::env::temp_dir().join(format!("skiff-jr-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn private(cmd: &mut Command, dir: &Path) {
    cmd.env("SKIFF_SOCKET", dir.join("skiffd.sock"))
        .env("SKIFF_STATE", dir.join("workspace.json"))
        .env("SKIFF_CONFIG", dir.join("projects.toml"))
        .env("SKIFF_LEDGER", dir.join("ledger.db"))
        .env("SKIFF_SHELL_ENV", "0")
        .env("SKIFF_SCHEDULES", "0")
        .env("SKIFF_WATCHER", "0")
        .env("SHELL", "/bin/sh")
        .env_remove("SKIFF_SESSION");
}

async fn start(dir: &Path, env: &[(&str, String)]) -> Daemon {
    let log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("daemon.log")).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_skiffd"));
    private(&mut cmd, dir);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).spawn().unwrap();
    let daemon = Daemon { child, dir: dir.to_path_buf() };
    connect(dir).await;
    daemon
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

fn stop(mut daemon: Daemon) {
    assert!(common::stop(&mut daemon.child, &daemon.dir));
    std::mem::forget(daemon);
}

/// The `skiff` beside skiffd. `cargo test -p skiffd` alone does not build it.
fn cli() -> Option<PathBuf> {
    let cli = Path::new(env!("CARGO_BIN_EXE_skiffd")).with_file_name("skiff");
    if !cli.is_file() {
        eprintln!("not run: no {} (build skiff-cli first)", cli.display());
        return None;
    }
    Some(cli)
}

fn skiff(cli: &Path, dir: &Path, args: &[&str]) -> (i32, String) {
    let mut cmd = Command::new(cli);
    private(&mut cmd, dir);
    let out = cmd.args(args).stdin(Stdio::null()).output().unwrap();
    (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// A ledger command as a person at a shell outside Skiff. It must work.
fn ledger(cli: &Path, dir: &Path, args: &[&str]) -> String {
    let mut all = vec!["ledger", "--person"];
    all.extend(args);
    let (code, out) = skiff(cli, dir, &all);
    assert_eq!(code, 0, "skiff {all:?}: {out}");
    out
}

/// One journal row.
#[derive(Debug, Clone)]
struct Change {
    id: String,
    op: String,
    uid: String,
    before: Value,
    after: Value,
}

fn journal(dir: &Path) -> Vec<Change> {
    // No ledger yet: no change yet.
    if !dir.join("ledger.db").exists() {
        return Vec::new();
    }
    let db = Connection::open(dir.join("ledger.db")).unwrap();
    let image = |t: Option<String>| t.map_or(Value::Null, |t| serde_json::from_str(&t).unwrap());
    let mut st = db.prepare("SELECT id, op, uid, before, after FROM journal ORDER BY n").unwrap();
    let rows = st.query_map([], |r| Ok(Change { id: r.get(0)?, op: r.get(1)?, uid: r.get(2)?, before: image(r.get(3)?), after: image(r.get(4)?) })).unwrap();
    rows.map(Result::unwrap).collect()
}

/// The parts of a task that the commands of these tests change.
const PARTS: [&str; 8] = ["uid", "state", "parent", "title", "task", "reported_at", "closed_at", "reopened_at"];

fn parts(image: &Value) -> Vec<Value> {
    PARTS.iter().map(|p| image[*p].clone()).collect()
}

/// The journal, played from its first row, gives the table as it is now.
/// Each row carries on from the image before it: nothing was left out and
/// nothing is there twice.
fn the_journal_gives_the_table(dir: &Path) -> Vec<Change> {
    let changes = journal(dir);
    let mut now: BTreeMap<String, Value> = BTreeMap::new();
    for c in &changes {
        match c.op.as_str() {
            "insert" => {
                assert!(c.before.is_null(), "{c:?}");
                assert!(now.insert(c.uid.clone(), c.after.clone()).is_none(), "{c:?}");
            }
            "update" => {
                assert_ne!(c.before, c.after, "{c:?}");
                assert_eq!(now.insert(c.uid.clone(), c.after.clone()), Some(c.before.clone()), "{c:?}");
            }
            "delete" => {
                assert!(c.after.is_null(), "{c:?}");
                assert_eq!(now.remove(&c.uid), Some(c.before.clone()), "{c:?}");
            }
            other => panic!("op {other}"),
        }
    }
    let db = Connection::open(dir.join("ledger.db")).unwrap();
    let cols = PARTS.iter().map(|p| format!("'{p}', {p}")).collect::<Vec<_>>().join(", ");
    let mut st = db.prepare(&format!("SELECT json_object({cols}) FROM tasks ORDER BY uid")).unwrap();
    let table: Vec<Vec<Value>> = st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(|t| parts(&serde_json::from_str(&t.unwrap()).unwrap())).collect();
    assert_eq!(now.values().map(parts).collect::<Vec<_>>(), table);
    changes
}

fn uid_of(dir: &Path, task: &str) -> String {
    Connection::open(dir.join("ledger.db")).unwrap().query_row("SELECT uid FROM tasks WHERE task = ?1", [task], |r| r.get(0)).unwrap()
}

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

/// Polls until the log holds `n` events of `kind`, and gives those.
async fn until_kind(c: &Client, kind: &str, n: usize) -> Vec<LogEvent> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let events: Vec<LogEvent> = all(c).await.into_iter().filter(|e| e.kind == kind).collect();
        if events.len() >= n {
            return events;
        }
        assert!(Instant::now() < until, "{} of {n} {kind}", events.len());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Each command that changes a task gives one journal row for each row it
/// changed, with both images. So does an `UPDATE` by hand in stock sqlite3,
/// and a row that a trigger changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_change_of_a_task_is_one_journal_row_with_both_images() {
    let Some(cli) = cli() else { return };
    let dir = scratch("rows");
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    let pane = c.create_session(SessionSpec { command: Some("/bin/sleep".into()), args: vec!["600".into()], cwd: Some(dir.clone()), ..Default::default() }).await.unwrap().id;
    let step = |args: &[&str]| -> Vec<Change> {
        let before = journal_len(&dir);
        ledger(&cli, &dir, args);
        the_journal_gives_the_table(&dir).split_off(before)
    };

    let new = step(&["add", "--plan", "--task", "the plan"]);
    let plan = uid_of(&dir, "the plan");
    assert_eq!(new.iter().map(|c| (c.op.as_str(), c.uid.as_str())).collect::<Vec<_>>(), [("insert", plan.as_str())]);
    assert_eq!(new[0].after["kind"], "plan");

    let new = step(&["add", "--task", "work 1", "--parent", &plan, "--pane", &pane, "--project", "p"]);
    let work = uid_of(&dir, "work 1");
    assert!(new.iter().any(|c| c.op == "insert" && c.uid == work && c.after["state"] == "pending"), "{new:?}");

    let new = step(&["update", &work, "--state", "sent"]);
    assert!(new.iter().any(|c| c.op == "update" && c.uid == work && c.before["state"] == "pending" && c.after["state"] == "sent"), "{new:?}");
    let new = step(&["update", &work, "--state", "done"]);
    assert!(new.iter().any(|c| c.uid == work && c.before["state"] == "sent" && c.after["state"] == "done"), "{new:?}");
    let new = step(&["report", &work]);
    assert!(new.iter().any(|c| c.uid == work && c.before["reported_at"].is_null() && c.after["reported_at"].is_string()), "{new:?}");
    // Every task of the plan is closed now, so the same command closed the plan: its own row.
    assert!(new.iter().any(|c| c.uid == plan && c.before["closed_at"].is_null() && c.after["closed_at"].is_string()), "{new:?}");
    // A task added under closed work opens its ancestor again: two rows changed.
    let new = step(&["add", "--task", "work 2", "--parent", &plan, "--pane", &pane, "--project", "p"]);
    let second = uid_of(&dir, "work 2");
    assert!(new.iter().any(|c| c.op == "insert" && c.uid == second), "{new:?}");
    assert!(new.iter().any(|c| c.op == "update" && c.uid == plan && c.before["closed_at"].is_string() && c.after["closed_at"].is_null()), "{new:?}");
    let new = step(&["rm", &second]);
    assert!(new.iter().any(|c| c.op == "delete" && c.uid == second && c.before["task"] == "work 2"), "{new:?}");

    // By hand, in the system's sqlite3.
    let before = journal_len(&dir);
    let out = Command::new("sqlite3").arg(dir.join("ledger.db")).arg(format!("UPDATE tasks SET title = 'by hand' WHERE uid = '{work}';")).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let new = the_journal_gives_the_table(&dir).split_off(before);
    assert_eq!(new.len(), 1);
    assert_eq!((new[0].op.as_str(), new[0].uid.as_str(), &new[0].after["title"]), ("update", work.as_str(), &Value::from("by hand")));
    // An update that changes nothing is no change.
    let out = Command::new("sqlite3").arg(dir.join("ledger.db")).arg(format!("UPDATE tasks SET title = 'by hand' WHERE uid = '{work}';")).output().unwrap();
    assert!(out.status.success());
    assert_eq!(journal_len(&dir), before + 1);

    // Each row is one event, in the journal's order, with its id.
    let changes = journal(&dir);
    let events = until_kind(&c, TASK_CHANGED, changes.len()).await;
    assert_eq!(events.iter().map(|e| e.id.clone()).collect::<Vec<_>>(), changes.iter().map(|c| c.id.clone()).collect::<Vec<_>>());
    for (e, c) in events.iter().zip(&changes) {
        assert_eq!((e.task.as_deref(), &e.data["op"], &e.data["before"], &e.data["after"]), (Some(c.uid.as_str()), &Value::from(c.op.as_str()), &c.before, &c.after));
        assert!(e.at > 1_700_000_000_000, "{}", e.at);
    }
    let status = c.events_status().await.unwrap().unwrap().ingest.unwrap();
    assert_eq!((status.state.as_str(), status.high, status.journal), ("ok", changes.len() as u64, changes.len() as u64));
    let (code, text) = skiff(&cli, &dir, &["status"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(&format!("ingest    ledger ok   journal {0} of {0}", changes.len())), "{text}");
}

fn journal_len(dir: &Path) -> usize {
    journal(dir).len()
}

/// `skiff ledger update`, killed at any point: the row and its journal row
/// are both there, or neither is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_killed_update_leaves_the_row_and_its_journal_row_or_neither() {
    let Some(cli) = cli() else { return };
    let dir = scratch("kill");
    let _daemon = start(&dir, &[]).await;
    ledger(&cli, &dir, &["add", "--plan", "--task", "the plan"]);
    let plan = uid_of(&dir, "the plan");
    let mut ended = [0, 0];
    for i in 0..40u64 {
        let title = format!("title {i}");
        let mut cmd = Command::new(&cli);
        private(&mut cmd, &dir);
        let mut child = cmd.args(["ledger", "--person", "update", &plan, "--title", &title]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        tokio::time::sleep(Duration::from_micros(i * 700)).await;
        // This test's own child, not yet reaped: the kill can reach no other process.
        let _ = child.kill();
        let done = child.wait().unwrap().success();
        ended[usize::from(done)] += 1;
        let changes = the_journal_gives_the_table(&dir);
        let written = changes.last().is_some_and(|c| c.after["title"] == title.as_str());
        assert!(written || !done, "the command ended well and wrote nothing");
    }
    // Both ends were met: a kill before the write, and a command that ended.
    assert!(ended[0] > 0 && ended[1] > 0, "killed {} and ended {}", ended[0], ended[1]);
}

/// 1,200 journal rows written while skiffd is stopped are all in the log
/// after one start, in order, each one time. So are they after skiffd is
/// killed between the read and the commit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rows_written_while_skiffd_is_stopped_are_all_in_the_log_once_also_after_a_kill() {
    let Some(cli) = cli() else { return };
    let dir = scratch("ingest");
    let daemon = start(&dir, &[]).await;
    ledger(&cli, &dir, &["add", "--plan", "--task", "the plan"]);
    until_kind(&connect(&dir).await, TASK_CHANGED, 1).await;
    stop(daemon);

    let mut db = Connection::open(dir.join("ledger.db")).unwrap();
    let tx = db.transaction().unwrap();
    for i in 0..1200 {
        tx.execute("INSERT INTO tasks (uid, task, sent_at, state, updated_at) VALUES (?1, ?2, 'x', 'pending', 'x')", [format!("u{i:07}"), format!("task {i}")]).unwrap();
    }
    tx.commit().unwrap();
    drop(db);
    let changes = journal(&dir);
    assert_eq!(changes.len(), 1201);

    // Held after the first read of 500 rows, before its commit.
    let flag = dir.join("hold");
    std::fs::write(&flag, "").unwrap();
    let mut daemon = start(&dir, &[("SKIFF_EVENTS_HOLD", format!("ingest:{}", flag.display()))]).await;
    let until = Instant::now() + Duration::from_secs(10);
    while !flag.with_extension("held").exists() {
        assert!(Instant::now() < until, "the ingest did not reach the pause point");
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
    let events = until_kind(&c, TASK_CHANGED, 1201).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let events_later = until_kind(&c, TASK_CHANGED, 1201).await;
    assert_eq!(events_later.len(), 1201, "a row came twice");
    assert_eq!(events.iter().map(|e| e.id.clone()).collect::<Vec<_>>(), changes.iter().map(|c| c.id.clone()).collect::<Vec<_>>());
    assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
}

/// An older copy of the ledger is put back: one `log.gap`
/// (`ledger_rewound`), and the next change is in the log.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ledger_put_back_from_a_copy_is_one_gap_and_the_next_change_is_logged() {
    let Some(cli) = cli() else { return };
    let dir = scratch("rewind");
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    ledger(&cli, &dir, &["add", "--plan", "--task", "plan 1"]);
    let file = dir.join("ledger.db");
    Connection::open(&file).unwrap().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
    std::fs::copy(&file, dir.join("ledger.copy")).unwrap();
    ledger(&cli, &dir, &["add", "--plan", "--task", "plan 2"]);
    ledger(&cli, &dir, &["add", "--plan", "--task", "plan 3"]);
    until_kind(&c, TASK_CHANGED, 3).await;

    for ext in ["db-wal", "db-shm"] {
        let _ = std::fs::remove_file(file.with_extension(ext));
    }
    std::fs::rename(dir.join("ledger.copy"), &file).unwrap();
    let gaps = until_kind(&c, LOG_GAP, 1).await;
    assert_eq!(gaps[0].data["reason"], "ledger_rewound");
    ledger(&cli, &dir, &["add", "--plan", "--task", "plan 4"]);
    let changed = until_kind(&c, TASK_CHANGED, 4).await;
    assert_eq!(changed[3].data["after"]["task"], "plan 4");
    assert!(changed[3].seq > gaps[0].seq);
    assert_eq!(all(&c).await.iter().filter(|e| e.kind == LOG_GAP).count(), 1);
}

/// The released 2.3.3 `skiff` writes the file this build made, its change
/// is journaled, and the ledger works for both with no restore.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_released_skiff_writes_the_new_ledger_and_its_change_is_journaled() {
    let Some(cli) = cli() else { return };
    let Some(old) = std::env::var_os("SKIFF_RELEASED").map(|d| PathBuf::from(d).join("skiff")) else {
        eprintln!("not run: SKIFF_RELEASED is not set. Run: SKIFF_RELEASED=$(scripts/released-bin.sh) cargo test -p skiffd --test journal");
        return;
    };
    let said = Command::new(&old).arg("--version").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&said.stdout).trim(), "skiff 2.3.3");
    let dir = scratch("old");
    let _daemon = start(&dir, &[]).await;
    let c = connect(&dir).await;
    ledger(&cli, &dir, &["add", "--plan", "--task", "by the new skiff"]);
    let version = || Connection::open(dir.join("ledger.db")).unwrap().query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(version(), 16);

    ledger(&old, &dir, &["add", "--plan", "--task", "by the old skiff"]);
    let plan = uid_of(&dir, "by the old skiff");
    ledger(&old, &dir, &["update", &plan, "--title", "old title"]);
    assert!(ledger(&old, &dir, &["ls"]).contains("by the old skiff"));
    assert_eq!(version(), 16);
    let changes = the_journal_gives_the_table(&dir);
    assert!(changes.iter().any(|c| c.op == "insert" && c.uid == plan));
    assert!(changes.iter().any(|c| c.op == "update" && c.uid == plan && c.after["title"] == "old title"));
    let events = until_kind(&c, TASK_CHANGED, changes.len()).await;
    assert_eq!(events.len(), changes.len());
    // And the new skiff reads and writes it after the old one.
    ledger(&cli, &dir, &["update", &plan, "--title", "new title"]);
    assert!(ledger(&cli, &dir, &["ls"]).contains("by the new skiff"));
    the_journal_gives_the_table(&dir);
}

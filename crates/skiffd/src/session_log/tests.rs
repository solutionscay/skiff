use super::*;
use skiff_core::session::{ProgramStatus, Was};

/// A private folder for one test's log.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("skiffd-session-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn db(&self) -> PathBuf {
        self.0.join("session-log.db")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const T0: u64 = 1_700_000_000_000;

/// A claude session that started at `T0`, in `state`.
fn info(id: &str, state: &str) -> SessionInfo {
    let mut i: SessionInfo = serde_json::from_value(serde_json::json!({
        "id": id, "label": "claude", "role": "agent", "cwd": "/w/pier", "command": "claude", "args": [],
        "state": state, "cols": 80, "rows": 24, "pid": 1, "exit_code": null, "started_at": T0,
    }))
    .unwrap();
    i.was = Some(Was { agent: "claude".into(), title: None });
    i.foreground_program = Some("claude".into());
    i
}

fn report(state: &str, kind: Option<&str>, msg: &str) -> ProgramStatus {
    ProgramStatus {
        state: state.into(),
        kind: kind.map(str::to_owned),
        msg: Some(msg.into()),
        title: None,
        progress: None,
        app: Some("claude-code".into()),
        stalled: false,
        ended: false,
        children: vec![],
    }
}

fn with(mut i: SessionInfo, state: SessionState, report_: Option<ProgramStatus>) -> SessionInfo {
    i.state = state;
    i.waiting_cause = (state == SessionState::Waiting).then(|| "report".to_string());
    i.program_status = report_;
    i
}

/// Each transition row: (session, at, state, cause, kind, msg, code).
type Stored = (String, u64, String, Option<String>, Option<String>, Option<String>, Option<i32>);

fn stored(path: &Path) -> Vec<Stored> {
    let c = rusqlite::Connection::open(path).unwrap();
    let mut s = c.prepare("SELECT session, at, state, cause, kind, msg, code FROM transitions ORDER BY at, rowid").unwrap();
    s.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn states(path: &Path) -> Vec<(u64, String)> {
    stored(path).into_iter().map(|r| (r.1 - T0, r.2)).collect()
}

fn ended(path: &Path, id: &str) -> Option<u64> {
    let c = rusqlite::Connection::open(path).unwrap();
    c.query_row("SELECT ended_at FROM sessions WHERE id = ?1", [id], |r| r.get::<_, Option<i64>>(0)).unwrap().map(|t| t as u64)
}

/// Runs the writer's clock from `from` to `to` in 200 ms steps.
fn run_clock(w: &mut Writer, from: u64, to: u64) {
    let mut t = from;
    while t <= to {
        w.tick(t);
        t += 200;
    }
}

/// #306: a turn of a reporting agent writes 2 rows and a wait 2 more; a
/// message change writes none; a flap under 2 s writes none.
#[test]
fn session_log_rows_on_change_only() {
    let d = Dir::new("change");
    let idle = info("aaaa00000001", "idle");
    let mut w = Writer::open(&d.db(), &[], T0).unwrap();
    w.created(&idle, T0);
    run_clock(&mut w, T0, T0 + 3000);
    // A turn: working, a few message changes, a wait for permission, back to
    // working, then idle.
    let working = |msg: &str| with(idle.clone(), SessionState::Working, Some(report("working", None, msg)));
    w.changed(&working("Reading files"), T0 + 10_000);
    for (n, msg) in ["Editing", "Running tests", "Writing"].iter().enumerate() {
        w.changed(&working(msg), T0 + 11_000 + n as u64 * 400);
    }
    run_clock(&mut w, T0 + 10_000, T0 + 20_000);
    let wait = with(idle.clone(), SessionState::Waiting, Some(report("blocked", Some("permission"), "Bash: rm -rf\ttarget")));
    w.changed(&wait, T0 + 20_000);
    run_clock(&mut w, T0 + 20_000, T0 + 30_000);
    w.changed(&working("Removing"), T0 + 30_000);
    run_clock(&mut w, T0 + 30_000, T0 + 40_000);
    // A flap: idle for 1 s, then working again.
    w.changed(&with(idle.clone(), SessionState::Idle, None), T0 + 40_000);
    w.changed(&working("More"), T0 + 41_000);
    run_clock(&mut w, T0 + 40_000, T0 + 50_000);
    w.changed(&with(idle.clone(), SessionState::Idle, None), T0 + 50_000);
    run_clock(&mut w, T0 + 50_000, T0 + 60_000);
    let rows = stored(&d.db());
    assert_eq!(
        rows.iter().map(|r| (r.1 - T0, r.2.as_str())).collect::<Vec<_>>(),
        [(0, "start"), (0, "idle"), (10_000, "working"), (20_000, "waiting"), (30_000, "working"), (50_000, "idle")],
    );
    let wait_row = &rows[3];
    assert_eq!((wait_row.3.as_deref(), wait_row.4.as_deref(), wait_row.5.as_deref()), (Some("report"), Some("permission"), Some("Bash: rm -rf target")));
}

/// #306: a start row with its sessions row, and an exit row that ends it;
/// a removed session that still ran ends with cause `kill`.
#[test]
fn session_log_start_and_exit_rows() {
    let d = Dir::new("start-exit");
    let mut w = Writer::open(&d.db(), &[], T0).unwrap();
    let a = info("aaaa00000001", "working");
    let mut b = info("bbbb00000002", "idle");
    b.coordinator = true;
    w.created(&a, T0);
    w.created(&b, T0);
    run_clock(&mut w, T0, T0 + 5000);
    w.exited("aaaa00000001", Some(3), T0 + 6000);
    w.removed("bbbb00000002", T0 + 7000);
    // An exit after the removal writes nothing more.
    w.exited("bbbb00000002", Some(1), T0 + 7100);
    w.flush(T0 + 8000);
    let rows = stored(&d.db());
    let of = |id: &str| rows.iter().filter(|r| r.0 == id).map(|r| (r.1 - T0, r.2.clone(), r.3.clone(), r.6)).collect::<Vec<_>>();
    assert_eq!(of("aaaa00000001"), [(0, "start".into(), None, None), (0, "working".into(), None, None), (6000, "exit".into(), Some("exit".into()), Some(3))]);
    assert_eq!(of("bbbb00000002"), [(0, "start".into(), None, None), (0, "idle".into(), None, None), (7000, "exit".into(), Some("kill".into()), None)]);
    assert_eq!(ended(&d.db(), "aaaa00000001"), Some(T0 + 6000));
    let c = rusqlite::Connection::open(d.db()).unwrap();
    let actor: Option<String> = c.query_row("SELECT actor FROM sessions WHERE id = 'bbbb00000002'", [], |r| r.get(0)).unwrap();
    assert_eq!(actor.as_deref(), Some("admiral"));
}

/// #306: the agent exits and the shell stays: one `shell` row with the
/// agent's exit code, and the shell's own commands write nothing.
#[test]
fn session_log_shell_row_after_the_agent() {
    let d = Dir::new("shell");
    let mut w = Writer::open(&d.db(), &[], T0).unwrap();
    let a = info("aaaa00000001", "idle");
    w.created(&a, T0);
    run_clock(&mut w, T0, T0 + 3000);
    let mut handed = a.clone();
    handed.agent_exit = Some(0);
    w.changed(&handed, T0 + 5000);
    let mut shell = handed.clone();
    shell.agent_exit = None;
    shell.foreground_program = Some("bash".into());
    shell.state = SessionState::Working;
    w.changed(&shell, T0 + 6000);
    run_clock(&mut w, T0 + 5000, T0 + 9000);
    // The pane is seen: `agent_exit` goes, and the shell stays a shell.
    let mut seen = shell.clone();
    seen.state = SessionState::Idle;
    w.changed(&seen, T0 + 9000);
    run_clock(&mut w, T0 + 9000, T0 + 12_000);
    assert_eq!(states(&d.db()), [(0, "start".into()), (0, "idle".into()), (5000, "shell".into())]);
    assert_eq!(stored(&d.db())[2].6, Some(0));
    // An agent in front again draws its states again.
    let back = with(a.clone(), SessionState::Working, None);
    w.changed(&back, T0 + 20_000);
    run_clock(&mut w, T0 + 20_000, T0 + 23_000);
    assert_eq!(states(&d.db()).last(), Some(&(20_000, "working".into())));
}

/// #306: a reload writes what it holds, and the new image writes no start
/// row for the sessions it adopts, only a row where the state moved on.
#[test]
fn session_log_reload_writes_no_start_rows() {
    let d = Dir::new("reload");
    let a = info("aaaa00000001", "idle");
    let b = info("bbbb00000002", "idle");
    let mut w = Writer::open(&d.db(), &[], T0).unwrap();
    w.created(&a, T0);
    w.created(&b, T0);
    run_clock(&mut w, T0, T0 + 3000);
    // A change still in its hold at the hand-over is written, not lost.
    w.changed(&with(a.clone(), SessionState::Working, None), T0 + 4000);
    w.flush(T0 + 4500);
    drop(w);
    let before = stored(&d.db()).len();
    // The new image: `a` works on, `b` went waiting during the hand-over.
    let live = [with(a.clone(), SessionState::Working, None), with(b.clone(), SessionState::Waiting, None)];
    let mut w = Writer::open(&d.db(), &live, T0 + 5000).unwrap();
    run_clock(&mut w, T0 + 5000, T0 + 8000);
    let rows = stored(&d.db());
    assert_eq!(rows.iter().filter(|r| r.2 == "start").count(), 2, "no start row for adopted sessions");
    assert_eq!(rows.len(), before + 1);
    assert_eq!((rows[before].0.as_str(), rows[before].1 - T0, rows[before].2.as_str()), ("bbbb00000002", 5000, "waiting"));
    assert_eq!(rows.iter().find(|r| r.0 == "aaaa00000001" && r.2 == "working").map(|r| r.1 - T0), Some(4000));
}

/// #306: after a daemon restart, a session with no exit row that does not
/// run ends `lost` at the newest row's time. The restored session under the
/// same id is a new session with its own start row.
#[test]
fn session_log_restart_ends_lost_sessions() {
    let d = Dir::new("restart");
    let a = info("aaaa00000001", "idle");
    let b = info("bbbb00000002", "idle");
    let mut w = Writer::open(&d.db(), &[], T0).unwrap();
    w.created(&a, T0);
    w.created(&b, T0);
    run_clock(&mut w, T0, T0 + 3000);
    w.changed(&with(b.clone(), SessionState::Working, None), T0 + 9000);
    run_clock(&mut w, T0 + 9000, T0 + 12_000);
    drop(w);
    // Restart: `a` comes back as a shell with a new start time.
    let mut restored = info("aaaa00000001", "idle");
    restored.started_at = T0 + 60_000;
    restored.was = None;
    restored.foreground_program = Some("bash".into());
    // A restore keeps the last agent's exit code: no hand-over in this session.
    restored.agent_exit = Some(3);
    let mut w = Writer::open(&d.db(), std::slice::from_ref(&restored), T0 + 60_000).unwrap();
    w.flush(T0 + 61_000);
    let rows = stored(&d.db());
    let lost: Vec<_> = rows.iter().filter(|r| r.3.as_deref() == Some("lost")).map(|r| (r.0.as_str(), r.1 - T0)).collect();
    assert_eq!(lost, [("aaaa00000001", 9000), ("bbbb00000002", 9000)]);
    let c = rusqlite::Connection::open(d.db()).unwrap();
    let n: i64 = c.query_row("SELECT COUNT(*) FROM sessions WHERE id = 'aaaa00000001'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2, "the restored session has its own row");
    let starts: Vec<u64> = rows.iter().filter(|r| r.0 == "aaaa00000001" && r.2 == "start").map(|r| r.1 - T0).collect();
    assert_eq!(starts, [0, 60_000]);
    let after: Vec<&str> = rows.iter().filter(|r| r.0 == "aaaa00000001" && r.1 >= T0 + 60_000).map(|r| r.2.as_str()).collect();
    assert_eq!(after, ["start", "idle"], "a restored shell is no agent's exit");
}

/// #306: rows older than `log_days` go, sessions that ended before then go,
/// and the file shrinks. `0` keeps all.
#[test]
fn session_log_prune_drops_old_rows_and_shrinks() {
    let d = Dir::new("prune");
    let mut w = Writer::open(&d.db(), &[], T0).unwrap();
    // 400 sessions 40 days ago, each with long wait messages, all ended.
    let old = T0 - 40 * DAY_MS;
    let long = "x".repeat(110);
    for n in 0..400 {
        let mut i = info(&format!("{n:012x}"), "idle");
        i.started_at = old;
        w.created(&i, old);
        w.tick(old + 3000);
        let mut wait = with(i.clone(), SessionState::Waiting, Some(report("blocked", Some("question"), &format!("{n} {long}"))));
        wait.started_at = old;
        w.changed(&wait, old + 5000);
        w.tick(old + 8000);
        w.exited(&i.id, Some(0), old + 9000);
    }
    w.flush(old + 10_000);
    // One session from today.
    let fresh = info("ffff00000001", "idle");
    w.created(&fresh, T0);
    w.flush(T0 + 1000);
    w.prune(0, T0 + 2000);
    assert_eq!(stored(&d.db()).len(), 400 * 4 + 2, "0 keeps all");
    // On disk: the file and its write-ahead log.
    let size = || ["", "-wal"].iter().map(|x| std::fs::metadata(format!("{}{x}", d.db().display())).map_or(0, |m| m.len())).sum::<u64>();
    rusqlite::Connection::open(d.db()).unwrap().execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    let big = size();
    w.prune(30, T0 + 2000);
    let small = size();
    assert_eq!(states(&d.db()), [(0, "start".into()), (0, "idle".into())]);
    let c = rusqlite::Connection::open(d.db()).unwrap();
    let n: i64 = c.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
    assert!(small < big, "the file shrinks: {big} -> {small}");
}

/// #308: a session that runs across the cutoff keeps its last row before
/// it, so a wait that began before the cutoff still reads as its state
/// where the kept rows start. Its older rows go.
#[test]
fn session_log_prune_keeps_the_state_at_the_cutoff() {
    let d = Dir::new("prune-baseline");
    let mut w = Writer::open(&d.db(), &[], T0).unwrap();
    let i = info("aaaa00000001", "idle");
    w.created(&i, T0);
    w.tick(T0 + 3000);
    w.changed(&with(i.clone(), SessionState::Working, None), T0 + 4000);
    w.tick(T0 + 7000);
    w.changed(&with(i.clone(), SessionState::Waiting, Some(report("blocked", Some("permission"), "Bash"))), T0 + 8000);
    w.tick(T0 + 11_000);
    w.flush(T0 + 12_000);
    // 31 days later, still waiting: the cutoff falls inside the wait.
    w.prune(30, T0 + 31 * DAY_MS);
    assert_eq!(states(&d.db()), [(8000, "waiting".into())], "the wait stays; the rows before it go");
    // The session ends after the cutoff: at the next prune, its wait still stays.
    w.exited(&i.id, Some(0), T0 + 31 * DAY_MS + 1000);
    w.flush(T0 + 31 * DAY_MS + 2000);
    w.prune(30, T0 + 31 * DAY_MS + 3000);
    assert_eq!(states(&d.db()).first(), Some(&(8000, "waiting".into())));
    // Once it ended before the cutoff, it goes with its rows.
    w.prune(30, T0 + 62 * DAY_MS);
    assert!(stored(&d.db()).is_empty());
}

/// A working program that goes quiet writes `working` with cause `stalled`;
/// output again writes plain `working`.
#[test]
fn session_log_stalled_is_working_with_a_cause() {
    let d = Dir::new("stalled");
    let idle = info("aaaa00000009", "idle");
    let mut w = Writer::open(&d.db(), &[], T0).unwrap();
    w.created(&idle, T0);
    run_clock(&mut w, T0, T0 + 3000);
    let working = |stalled: bool| with(idle.clone(), SessionState::Working, Some(ProgramStatus { stalled, ..report("working", None, "1 shell") }));
    w.changed(&working(false), T0 + 10_000);
    run_clock(&mut w, T0 + 10_000, T0 + 20_000);
    w.changed(&working(true), T0 + 310_000);
    run_clock(&mut w, T0 + 310_000, T0 + 320_000);
    w.changed(&working(false), T0 + 400_000);
    run_clock(&mut w, T0 + 400_000, T0 + 410_000);
    let rows: Vec<_> = stored(&d.db()).into_iter().map(|r| (r.1 - T0, r.2, r.3)).collect();
    assert_eq!(&rows[2..], [(10_000, "working".into(), None), (310_000, "working".into(), Some("stalled".into())), (400_000, "working".into(), None)]);
}

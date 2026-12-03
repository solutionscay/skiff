use super::*;
use skiff_host_api::{Capability, Request};

/// skiffd's schema (`skiffd/src/session_log/db.rs`), as a log on disk has it.
const SCHEMA: &str = "
PRAGMA auto_vacuum = INCREMENTAL;
PRAGMA journal_mode = WAL;
CREATE TABLE sessions (id TEXT NOT NULL, started_at INTEGER NOT NULL, ended_at INTEGER, actor TEXT, agent TEXT, name TEXT, cwd TEXT NOT NULL, PRIMARY KEY (id, started_at));
CREATE TABLE transitions (session TEXT NOT NULL, at INTEGER NOT NULL, state TEXT NOT NULL, cause TEXT, kind TEXT, msg TEXT, code INTEGER);
CREATE INDEX transitions_at ON transitions(at);
CREATE INDEX transitions_session ON transitions(session, at);
PRAGMA user_version = 1;
";

struct Log(PathBuf);

impl Log {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("skiff-host-session-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("session-log.db");
        Connection::open(&file).unwrap().execute_batch(SCHEMA).unwrap();
        Self(file)
    }
    fn session(&self, id: &str, started_at: u64, ended_at: Option<u64>, cwd: &str) {
        let c = Connection::open(&self.0).unwrap();
        c.execute(
            "INSERT INTO sessions (id, started_at, ended_at, actor, agent, name, cwd) VALUES (?1, ?2, ?3, NULL, 'claude', 'pane', ?4)",
            params![id, started_at as i64, ended_at.map(|t| t as i64), cwd],
        )
        .unwrap();
    }
    fn rows(&self, rows: &[(&str, u64, &str)]) {
        let mut c = Connection::open(&self.0).unwrap();
        let tx = c.transaction().unwrap();
        for (id, at, state) in rows {
            let cause = (*state == "waiting").then_some("report");
            tx.execute("INSERT INTO transitions (session, at, state, cause) VALUES (?1, ?2, ?3, ?4)", params![id, *at as i64, state, cause]).unwrap();
        }
        tx.commit().unwrap();
    }
    fn read(&self, from: u64, to: u64, min_ms: u64, max: usize) -> HostSessionLog {
        self.read_bytes(from, to, min_ms, max, STATE_BYTES)
    }
    fn read_bytes(&self, from: u64, to: u64, min_ms: u64, max: usize, bytes: usize) -> HostSessionLog {
        read(&self.0, host(), from, to, min_ms, max, bytes, &|cwd: &str| cwd.strip_prefix("/w/").map(str::to_owned)).unwrap()
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

fn host() -> HostId {
    HostId::try_from("host-1".to_string()).unwrap()
}

fn shape(log: &HostSessionLog) -> Vec<(String, u64, String)> {
    log.transitions.iter().map(|t| (t.session.clone(), t.at, t.state.clone())).collect()
}

fn row(id: &str, at: u64, state: &str) -> (String, u64, String) {
    (id.into(), at, state.into())
}

/// #306: the window's sessions with their project, their rows in it, and
/// each one's state at `from` from its last row before it.
#[test]
fn session_log_range_and_the_state_at_from() {
    let log = Log::new("range");
    log.session("a", 1000, None, "/w/pier");
    log.session("b", 2000, Some(3000), "/w/dock");
    log.session("c", 9000, None, "/elsewhere");
    log.rows(&[("a", 1000, "start"), ("a", 1500, "working"), ("a", 4000, "waiting"), ("a", 6000, "idle")]);
    log.rows(&[("b", 2000, "start"), ("b", 2500, "idle"), ("b", 3000, "exit"), ("c", 9000, "start")]);
    let out = log.read(3500, 8000, 0, SESSION_LOG_MAX);
    assert_eq!(out.host_id, host());
    assert_eq!(out.sessions.iter().map(|s| (s.id.as_str(), s.project.as_deref())).collect::<Vec<_>>(), [("a", Some("pier"))], "b ended before, c starts after");
    assert_eq!(shape(&out), [row("a", 1500, "working"), row("a", 4000, "waiting"), row("a", 6000, "idle")]);
    assert!(!out.truncated);
    // A missing log is an empty one.
    let none = read(Path::new("/nonexistent/session-log.db"), host(), 0, 10, 0, 10, STATE_BYTES, &|_: &str| None).unwrap();
    assert!(none.sessions.is_empty() && none.transitions.is_empty());
}

/// #306: at most the bound, the newest kept and `truncated` said; a cut
/// row becomes its session's state at the start of what stays.
#[test]
fn session_log_bound_keeps_the_newest() {
    let log = Log::new("bound");
    log.session("a", 0, None, "/w/pier");
    let rows: Vec<(&str, u64, &str)> = (0..50u64).map(|n| ("a", n * 1000, if n % 2 == 0 { "working" } else { "idle" })).collect();
    log.rows(&rows);
    let out = log.read(0, 100_000, 0, 10);
    assert!(out.truncated);
    assert_eq!(out.transitions.len() + out.sessions.len(), 10, "sessions and transitions share the bound");
    assert_eq!(out.transitions.last().unwrap().at, 49_000, "the newest stay");
    assert_eq!(out.transitions[0].at, 41_000, "the last cut row gives the state where the rows start");
    // #308: the reply says where the rows it holds start, so the client reads the rest.
    assert_eq!(out.covered_from, Some(41_001));
    assert!(out.transitions[1..].iter().all(|t| t.at >= 41_001));
    // The range before it reads whole on its own.
    let rest = log.read(0, 41_000, 0, 50);
    assert!(!rest.truncated && rest.covered_from.is_none());
    let full = log.read(0, 100_000, 0, SESSION_LOG_MAX);
    assert!(!full.truncated);
    assert_eq!(full.covered_from, None);
    assert_eq!(full.transitions.len(), 50);
}

/// #308: many short sessions bound the reply too. The newest ends stay, and
/// the reply starts after the first one cut.
#[test]
fn session_log_bound_counts_sessions() {
    let log = Log::new("sessions");
    let ids: Vec<String> = (0..20u64).map(|n| format!("s{n:02}")).collect();
    for (n, id) in ids.iter().enumerate() {
        let n = n as u64;
        log.session(id, n * 1000, Some(n * 1000 + 500), "/w/pier");
        log.rows(&[(id, n * 1000, "start"), (id, n * 1000 + 500, "exit")]);
    }
    let out = log.read(0, 100_000, 0, 16);
    assert!(out.truncated);
    assert_eq!(out.sessions.len(), 4, "a quarter of the bound");
    assert_eq!(out.sessions[0].id, "s16");
    assert_eq!(out.covered_from, Some(15_501), "after the end of the first session cut");
    assert!(out.transitions.iter().all(|t| t.at >= 15_501));
}

/// #308: after a prune, a session that runs across the cutoff keeps its last
/// row before it (skiffd's `Db::prune`). A wait that began before the cutoff
/// is its state at the window's start.
#[test]
fn session_log_wait_across_the_cutoff() {
    let log = Log::new("cutoff");
    log.session("a", 1000, Some(500_000), "/w/pier");
    // What the prune left: the wait, then the rows after the cutoff.
    log.rows(&[("a", 5000, "waiting"), ("a", 400_000, "working"), ("a", 500_000, "exit")]);
    let out = log.read(100_000, 450_000, 0, SESSION_LOG_MAX);
    assert_eq!(shape(&out), [row("a", 5000, "waiting"), row("a", 400_000, "working")]);
    assert_eq!(out.transitions[0].cause.as_deref(), Some("report"));
}

/// #306: working and idle spans shorter than `min_ms` merge into the
/// stronger neighbor; a wait, a start and an exit always stay.
#[test]
fn session_log_min_ms_merge_keeps_waits() {
    let log = Log::new("merge");
    log.session("a", 0, Some(20_000), "/w/pier");
    log.rows(&[
        ("a", 0, "start"),
        ("a", 100, "idle"),
        ("a", 200, "working"),
        ("a", 5000, "waiting"),
        ("a", 5050, "working"),
        ("a", 5100, "idle"),
        ("a", 10_000, "working"),
        ("a", 10_100, "waiting"),
        ("a", 10_150, "idle"),
        ("a", 20_000, "exit"),
    ]);
    let out = log.read(0, 30_000, 500, SESSION_LOG_MAX);
    assert_eq!(
        shape(&out),
        [row("a", 0, "start"), row("a", 100, "working"), row("a", 5000, "waiting"), row("a", 5050, "idle"), row("a", 10_100, "waiting"), row("a", 10_150, "idle"), row("a", 20_000, "exit")],
    );
}

/// #306: a Host without `session_log@1` refuses the request by its Hello,
/// and the reply of a newer Host reads without the optional fields.
#[test]
fn session_log_an_older_host() {
    let request = Request::SessionLog { from: 0, to: 1, min_ms: 0, tasks: false };
    assert_eq!(request.capability(), Some(Capability::session_log()));
    let old: serde_json::Value = serde_json::json!({ "cmd": "session_log", "from": 5, "to": 9 });
    assert_eq!(serde_json::from_value::<Request>(old).unwrap(), Request::SessionLog { from: 5, to: 9, min_ms: 0, tasks: false });
    // #308: an older app's request has no `tasks`, and a request without it says nothing new.
    assert_eq!(serde_json::to_value(&request).unwrap(), serde_json::json!({ "cmd": "session_log", "from": 0, "to": 1, "min_ms": 0 }));
    let reply = serde_json::json!({ "host_id": "h", "sessions": [{ "id": "a", "started_at": 1, "cwd": "/" }], "transitions": [{ "session": "a", "at": 1, "state": "start" }] });
    let log: HostSessionLog = serde_json::from_value(reply).unwrap();
    assert!(!log.truncated && log.sessions[0].ended_at.is_none());
    assert!(log.covered_from.is_none() && log.tasks.is_none() && !log.tasks_truncated);
}

/// A ledger row of work `head` (its own head when `None`), sent at `sent`, with a task text of `len` bytes.
fn work_row(uid: &str, head: Option<&str>, sent: &str, len: usize) -> skiff_host_api::HostLedgerRow {
    serde_json::from_value(serde_json::json!({
        "id": 1, "uid": uid, "kind": if head.is_some() { "task" } else { "plan" }, "owner": "grand", "parent": head,
        "pane_id": null, "pane_gen": null, "project": "", "task": "x".repeat(len), "sent_at": sent, "title": null,
        "state": "done", "updated_at": sent, "closed_at": null, "gone_at": null, "bucket": "finished", "result_exists": false,
    }))
    .unwrap()
}

/// #308: the encoded state log stays within its bytes: a cut keeps the
/// newest rows and says where they start.
#[test]
fn session_log_bound_counts_bytes() {
    let log = Log::new("bytes");
    log.session("a", 0, None, "/w/pier");
    let rows: Vec<(&str, u64, &str)> = (0..400u64).map(|n| ("a", n * 1000, if n % 2 == 0 { "working" } else { "waiting" })).collect();
    log.rows(&rows);
    let out = log.read_bytes(0, 1_000_000, 0, SESSION_LOG_MAX, 8 * 1024);
    assert!(out.truncated);
    assert!(serde_json::to_vec(&out).unwrap().len() <= 8 * 1024 + 200, "within the bytes, less the envelope");
    let start = out.covered_from.unwrap();
    assert!(out.transitions[1..].iter().all(|t| t.at >= start));
    assert_eq!(out.transitions.last().unwrap().at, 399_000, "the newest stay");
}

/// #308: work too large for the reply is cut to whole work heads, the newest
/// first, and says so; the state log is whole. A ledger that cannot be read
/// leaves the work out and the state log still comes.
#[test]
fn session_log_work_never_costs_the_state_log() {
    let log = Log::new("work");
    log.session("a", 0, None, "/w/pier");
    log.rows(&[("a", 0, "start"), ("a", 500, "working"), ("a", 900, "waiting")]);
    let state = log.read(0, 1000, 0, SESSION_LOG_MAX);
    // 20 plans of 2 rows, each about 100 KiB: 4 MiB, over a 1 MiB reply.
    let mut rows = Vec::new();
    for n in 0..20 {
        let sent = format!("2026-11-29T00:{n:02}:00Z");
        rows.push(work_row(&format!("p{n:02}"), None, &sent, 10));
        rows.push(work_row(&format!("t{n:02}a"), Some(&format!("p{n:02}")), &sent, 50 * 1024));
        rows.push(work_row(&format!("t{n:02}b"), Some(&format!("p{n:02}")), &sent, 50 * 1024));
    }
    let mut big = state.clone();
    attach_work(&mut big, Ok(Some(rows)), 1024 * 1024);
    assert_eq!(big.transitions, state.transitions, "the state log is whole");
    assert!(big.tasks_truncated);
    assert!(serde_json::to_vec(&big).unwrap().len() <= 1024 * 1024);
    let kept: Vec<&str> = big.tasks.as_ref().unwrap().iter().map(|r| r.uid.as_str()).collect();
    assert!(kept.len() >= 3 && kept.len() % 3 == 0, "whole heads: {kept:?}");
    assert!(kept.contains(&"p19") && !kept.contains(&"p00"), "the newest work first");
    // An unreadable ledger: no work, the same state log.
    let mut bad = state.clone();
    attach_work(&mut bad, Err(skiff_host_api::Error::Invalid { message: "old ledger".into() }), 1024 * 1024);
    assert_eq!(bad, state);
    // Small work fits whole.
    let mut small = state.clone();
    attach_work(&mut small, Ok(Some(vec![work_row("p1", None, "2026-11-29T00:00:00Z", 10)])), 1024 * 1024);
    assert!(!small.tasks_truncated && small.tasks.as_ref().unwrap().len() == 1);
}

/// #308: the bytes count each session with its project, as it goes out: a
/// long project name on many sessions still fits the state bound, and the
/// reply's start is where the rows it holds start.
#[test]
fn session_log_bound_counts_project_names() {
    let log = Log::new("projects");
    let n = 2_400u64;
    {
        let mut c = Connection::open(&log.0).unwrap();
        let tx = c.transaction().unwrap();
        for i in 0..n {
            let id = format!("s{i:05}");
            tx.execute("INSERT INTO sessions (id, started_at, ended_at, agent, cwd) VALUES (?1, ?2, ?3, 'claude', '/w/pier')", params![id, (i * 1000) as i64, (i * 1000 + 500) as i64]).unwrap();
            tx.execute("INSERT INTO transitions (session, at, state) VALUES (?1, ?2, 'working')", params![id, (i * 1000) as i64]).unwrap();
        }
        tx.commit().unwrap();
    }
    let name = "p".repeat(3_500);
    let out = read(&log.0, host(), 0, n * 1000, 0, SESSION_LOG_MAX, STATE_BYTES, &|_: &str| Some(name.clone())).unwrap();
    let bytes = serde_json::to_vec(&out).unwrap().len();
    assert!(bytes <= STATE_BYTES, "{bytes} bytes");
    assert!(out.truncated);
    let start = out.covered_from.unwrap();
    assert!(out.sessions.iter().all(|s| s.project.as_deref() == Some(name.as_str()) && s.ended_at.unwrap() >= start));
    assert!(out.transitions.iter().all(|t| t.at >= start || out.sessions.iter().any(|s| s.id == t.session)));
    assert_eq!(out.sessions.last().unwrap().id, format!("s{:05}", n - 1), "the newest stay");
}

/// #308: a byte cut counts every row of a group at one time, so a burst at
/// the oldest time goes and the newer rows that fit stay.
#[test]
fn session_log_byte_cut_counts_a_whole_burst() {
    let log = Log::new("burst");
    log.session("a", 0, None, "/w/pier");
    let burst: Vec<(&str, u64, &str)> = (0..50).map(|n| ("a", 0, if n % 2 == 0 { "working" } else { "waiting" })).collect();
    log.rows(&burst);
    log.rows(&[("a", 1000, "working"), ("a", 2000, "waiting"), ("a", 3000, "working"), ("a", 4000, "waiting"), ("a", 5000, "working")]);
    // What the rows after the burst take, with the state at their start.
    let fits = serde_json::to_vec(&log.read(1, 10_000, 0, SESSION_LOG_MAX)).unwrap().len() + 64;
    let out = log.read_bytes(0, 10_000, 0, SESSION_LOG_MAX, fits);
    assert_eq!(out.covered_from, Some(1));
    assert_eq!(out.transitions.iter().filter(|t| t.at > 0).count(), 5, "the newer rows stay");
}

/// #322: a row's changes are its changes of state, and only when the log
/// holds the row's first write. A row whose start the log lost has none, so
/// the Recorder draws its plain bracket.
#[test]
fn a_row_has_changes_only_when_the_log_holds_its_first_write() {
    let event = |seq: u64, task: &str, before: Option<&str>, after: Option<&str>| -> skiff_core::events::LogEvent {
        let image = |s: Option<&str>| s.map_or(serde_json::Value::Null, |s| serde_json::json!({ "state": s, "title": seq }));
        serde_json::from_value(serde_json::json!({
            "v": 1, "id": format!("e{seq}"), "log": "l", "seq": seq, "at": seq * 1000, "kind": "task.changed", "task": task,
            "data": { "op": "update", "before": image(before), "after": image(after) },
        }))
        .unwrap()
    };
    let events = [
        event(1, "whole", None, Some("pending")),
        event(2, "whole", Some("pending"), Some("sent")),
        // Another field changed: no change of state.
        event(3, "whole", Some("sent"), Some("sent")),
        event(4, "late", Some("sent"), Some("blocked")),
        event(5, "whole", Some("sent"), Some("done")),
        event(6, "whole", Some("done"), None),
    ];
    let mut changes = HashMap::new();
    changes_of(&events, &mut changes);
    let change = |at: u64, state: &str| TaskChange { at, state: state.into() };
    assert_eq!(changes.get("whole"), Some(&vec![change(1000, "pending"), change(2000, "sent"), change(5000, "done")]));
    assert_eq!(changes.get("late"), None);
    // #322: a reply from an older Host has no history, and a row without changes says nothing new.
    let row = work_row("a", None, "2026-01-01T00:00:00Z", 1);
    assert!(row.changes.is_empty() && !serde_json::to_string(&row).unwrap().contains("changes"));
}

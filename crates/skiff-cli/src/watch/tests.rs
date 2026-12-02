//! The watcher's tests, on fake session lists and ledger rows; `row` also serves `sessions`' tests.

use super::*;


fn info(id: &str, state: &str, unread: bool) -> SessionInfo {
    serde_json::from_value(serde_json::json!({
        "id": id, "label": id, "role": "agent", "cwd": "/", "command": "claude", "args": [],
        "state": state, "cols": 80, "rows": 24, "pid": null, "exit_code": null, "unread": unread,
    }))
    .unwrap()
}

#[cfg(unix)]
#[test]
fn a_new_file_at_the_path_is_a_new_build() {
    let dir = std::env::temp_dir().join(format!("skiff-watch-build-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("skiff");
    std::fs::write(&path, "old").unwrap();
    let b = Build { stamp: Build::stamp(&path).unwrap(), path: path.clone() };
    assert!(!b.replaced());
    // A build writes a new file, then links it in place of the old one.
    let new = dir.join("skiff.new");
    std::fs::write(&new, "new").unwrap();
    std::fs::rename(&new, &path).unwrap();
    // Too fresh: the build may still write it.
    assert!(!b.replaced());
    let old = std::time::SystemTime::now() - SETTLE * 2;
    File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
    assert!(b.replaced());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn only_the_agents_session_is_watched() {
    let mut agent = info("abc12345", "idle", false);
    agent.coordinator = true;
    let all = [agent, info("def67890", "idle", false)];
    assert_eq!(not_the_agent(&all, "abc12345", true), None);
    assert_eq!(not_the_agent(&all, "def67890", true).as_deref(), Some("skiff watch: def67890 is not a Skipper's session"));
    // An older daemon cannot tell, and an unknown session ends the watch as before.
    assert_eq!(not_the_agent(&all, "def67890", false), None);
    assert_eq!(not_the_agent(&all, "zzz", true), None);
}

pub(crate) fn row(id: i64, uid: &str, pane: &str, state: &str, gen: Option<i64>) -> ledger::Row {
    ledger::Row {
        id,
        uid: uid.into(),
        kind: "task".into(),
        parent: None,
        pane_id: Some(pane.into()),
        pane_gen: gen,
        project: String::new(),
        task: "t".into(),
        sent_at: String::new(),
        state: state.into(),
        result_path: None,
        reference: None,
        updated_at: String::new(),
        task_type: None,
        socket: None,
        reported_at: None,
        title: None,
        closed_at: None,
        gone_at: None,
        owner: ledger::GRAND.into(),
        work_dir: None,
        flushed_at: None,
        outcome: None,
        expects: None,
        commit_ref: None,
        schedule: None,
        bucket: None,
        agent_on: false,
        elsewhere: false,
        live: None,
        interrupted: None,
    }
}

fn born(mut s: SessionInfo, started_at: u64) -> SessionInfo {
    s.started_at = started_at;
    s
}

#[test]
fn follows_names_live_panes_with_an_open_task() {
    let all = [info("b", "working", false), info("a", "idle", false), info("skipper", "idle", false)];
    // A gone pane and the agent's own pane are not followed. Each pane once.
    let rows = [
        row(1, "u1", "b", "sent", None),
        row(2, "u2", "a", "pending", None),
        row(3, "u3", "b", "blocked", None),
        row(4, "u4", "gone", "sent", None),
        row(5, "u5", "skipper", "pending", None),
    ];
    assert_eq!(follows(&group(&rows, &all, &["skipper"]).0), ["a", "b"]);
    assert!(follows(&group(&[], &all, &["skipper"]).0).is_empty());
}

fn rows(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|l| l.to_string()).collect()
}

#[test]
fn finds_the_input_box() {
    let rule = "─".repeat(40);
    let found = |lines: &[&str], agent| input_box_rows(&rows(lines), agent);
    assert_eq!(found(&["done.", &rule, "❯", &rule, "  ? for shortcuts"], "claude"), Some(2..3));
    // Text in the box is no refusal: the send confirms its own paste.
    assert_eq!(found(&["done.", &rule, "❯ fix the", "  tests", &rule], "claude"), Some(2..4));
    assert_eq!(found(&["$ ls", "a b"], "claude"), None);
    assert_eq!(found(&["text", "› hello", ""], "codex"), Some(1..2));
}

/// A line that waits is logged once per reason, and shows as the failure
/// `held` after a minute. The end of the hold clears it.
#[test]
fn a_held_line_is_logged_and_shown() {
    let mut w = Watcher::default();
    assert_eq!(w.holds(Some("it works".into()), 1_000).as_deref(), Some("held: the agent cannot take a line: it works"));
    assert_eq!(w.holds(Some("it works".into()), 30_000), None);
    assert!(w.failure.is_none());
    assert!(w.holds(Some("its input box does not show".into()), 40_000).is_some(), "a new reason is logged");
    assert_eq!(w.holds(Some("its input box does not show".into()), 61_000), None);
    let f = w.failure.clone().expect("held for a minute");
    assert_eq!((f.kind.as_str(), f.message.as_str(), f.at), ("held", "its input box does not show", 1_000));
    assert_eq!(w.holds(None, 62_000), None);
    assert!(w.failure.is_none() && w.hold.is_none());
    // Another failure stays, and its end does not wait for the hold.
    w.failure = Some(skiff_core::session::WatchFailure { kind: "undelivered".into(), message: "x".into(), at: 5 });
    w.holds(Some("it works".into()), 100_000);
    w.holds(Some("it works".into()), 200_000);
    assert_eq!(w.failure.as_ref().unwrap().kind, "undelivered");
    w.holds(None, 201_000);
    assert_eq!(w.failure.as_ref().unwrap().kind, "undelivered");
}

/// One read of the facts for the grand Skipper, with these open rows.
fn read(w: &mut Watcher, rows: &[ledger::Row], all: &[SessionInfo]) -> Facts {
    w.facts(rows, &[], &[], &[], &[], all, &["skipper"])
}

fn keys(f: &Facts) -> Vec<&str> {
    f.tell.iter().map(|f| f.key.as_str()).collect()
}

/// A pane of generation 5 after `seq` turns.
fn pane_at(id: &str, state: &str, seq: u64) -> SessionInfo {
    let mut s = born(info(id, state, false), 5);
    s.turn.seq = seq;
    s
}

/// An empty outbox, as the ledger holds it.
fn outbox() -> rusqlite::Connection {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(skiff_client::ledger::OUTBOX).unwrap();
    db
}

/// Makes the facts the outbox rows of the grand Skipper. Returns the keys added.
fn sync(db: &mut rusqlite::Connection, f: &Facts) -> Vec<String> {
    let tell: Vec<(String, String)> = f.tell.iter().map(|f| (f.key.clone(), f.text.clone())).collect();
    ledger::outbox::sync(db, "grand", &tell, &f.keep).unwrap()
}

fn waiting(db: &rusqlite::Connection) -> Vec<String> {
    ledger::outbox::waiting(db, "grand").unwrap().into_iter().map(|e| e.text).collect()
}

#[test]
fn rows_that_name_one_pane_make_one_group() {
    let all = [pane_at("abc12345xyz", "idle", 0)];
    // An imported prefix row and a full-id row, the newer one first in id order.
    let rows = [row(4, "u1", "abc12345", "pending", None), row(7, "u2", "abc12345xyz", "pending", None)];
    let (groups, _) = group(&rows, &all, &["skipper"]);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].pending, ["u1", "u2"]);
    // The oldest pending task is named.
    assert_eq!(keys(&read(&mut Watcher::default(), &rows, &all)), ["pending:abc12345xyz:5:u1:0"]);
    // The agent's own pane is skipped.
    let all = [info("skipper", "idle", false)];
    assert!(group(&[row(1, "u1", "skipper", "pending", None)], &all, &["skipper"]).0.is_empty());
}

#[test]
fn a_task_on_another_socket_is_never_gone_here() {
    let here = Path::new("/tmp/here.sock");
    let mut theirs = row(1, "u1", "a", "sent", None);
    theirs.socket = Some("/tmp/other.sock".into());
    let mut mine = row(2, "u2", "b", "sent", None);
    mine.socket = Some(here.display().to_string());
    let (kept, line) = on_socket(vec![theirs, mine], here);
    assert_eq!(kept.iter().map(|r| r.uid.as_str()).collect::<Vec<_>>(), ["u2"]);
    assert_eq!(line, "tasks u1 belong to /tmp/other.sock; not followed here");
    // Neither pane is on this daemon: only the task of this socket is told gone.
    let f = read(&mut Watcher::default(), &kept, &[]);
    assert_eq!(keys(&f), ["gone:b"]);
    assert_eq!(f.tell[0].text, "pane b is gone: task u2 is open. Reassign each task or mark it done.");
}

/// The outbox tells a pane's turn once (#313). skiffd counts the turns, so
/// the fact needs no event and no unread mark. A watcher restart reads the
/// same fact and adds nothing. Work with no new turn (a shell the agent
/// left running) tells nothing. The next turn is a new fact.
#[test]
fn an_idle_pane_is_told_once_for_each_turn() {
    let rows = [row(1, "u1", "a", "sent", None)];
    let mut db = outbox();
    let mut w = Watcher::default();
    // At work: nothing to tell.
    let f = read(&mut w, &rows, &[pane_at("a", "working", 0)]);
    assert!(keys(&f).is_empty());
    assert!(sync(&mut db, &f).is_empty());
    // Its turn ended. The person looked at the pane already: told all the same.
    let idle = [pane_at("a", "idle", 1)];
    let f = read(&mut w, &rows, &idle);
    assert_eq!(keys(&f), ["turn:a:5:1"]);
    assert_eq!(sync(&mut db, &f), ["turn:a:5:1"]);
    assert_eq!(waiting(&db), ["pane a a is idle. Read it, then mark it seen."]);
    // The Skipper is busy for an hour: every read gives the same row.
    for _ in 0..3 {
        assert!(sync(&mut db, &read(&mut w, &rows, &idle)).is_empty());
    }
    assert_eq!(waiting(&db).len(), 1);
    // A new watcher (a build, a crash) before the delivery: the row still waits.
    let mut w = Watcher::default();
    assert!(sync(&mut db, &read(&mut w, &rows, &idle)).is_empty());
    let ids: Vec<i64> = ledger::outbox::waiting(&db, "grand").unwrap().iter().map(|e| e.id).collect();
    ledger::outbox::delivered(&mut db, &ids).unwrap();
    assert!(waiting(&db).is_empty());
    // And one after it: told already, not again.
    let mut w = Watcher::default();
    assert!(sync(&mut db, &read(&mut w, &rows, &idle)).is_empty());
    assert!(waiting(&db).is_empty());
    // Background work, then idle with the same turn count: nothing new.
    assert!(sync(&mut db, &read(&mut w, &rows, &[pane_at("a", "working", 1)])).is_empty());
    assert!(sync(&mut db, &read(&mut w, &rows, &idle)).is_empty());
    assert!(waiting(&db).is_empty());
    // The next turn, ended in an error.
    let mut failed = pane_at("a", "idle", 2);
    failed.turn.end = Some("error".into());
    assert_eq!(sync(&mut db, &read(&mut w, &rows, &[failed])), ["turn:a:5:2"]);
    assert_eq!(waiting(&db), ["pane a a failed. Read it, then mark it seen."]);
    // The task is closed: its fact is no longer true, and its row goes.
    assert!(sync(&mut db, &read(&mut w, &[], &[pane_at("a", "idle", 2)])).is_empty());
    assert!(waiting(&db).is_empty());
}

/// #313: a hand-off a project Skipper reported is a fact while the ledger
/// says so. It waits in the outbox across a watcher restart, is told once,
/// and its row goes when the grand Skipper reports it.
#[test]
fn a_reported_hand_off_waits_in_the_outbox_until_it_is_told() {
    let mut h = row(3, "59380b9e", "s1", "done", None);
    h.kind = "handoff".into();
    h.project = "skiff".into();
    let mut skipper = info("s1", "idle", false);
    skipper.skipper = Some("skiff".into());
    skipper.name = Some("skiff Skipper".into());
    let all = [skipper];
    let mut db = outbox();
    let read = |w: &mut Watcher, handed: &[ledger::Row]| w.facts(&[], &[], handed, &[], &[], &all, &["s1"]);
    let f = read(&mut Watcher::default(), std::slice::from_ref(&h));
    assert_eq!(f.tell[0].report.as_deref(), Some("59380b9e"));
    assert_eq!(sync(&mut db, &f), ["reported:59380b9e"]);
    assert_eq!(waiting(&db), ["The skiff Skipper reported hand-off 59380b9e. Read its result. Tell the person, then run skiff ledger report 59380b9e."]);
    // The first read of a new run tells it too: there is no baseline to miss it.
    assert!(sync(&mut db, &read(&mut Watcher::default(), std::slice::from_ref(&h))).is_empty());
    assert_eq!(waiting(&db).len(), 1);
    // Reported by hand before the line went: the fact is gone, and so is the row.
    assert!(sync(&mut db, &read(&mut Watcher::default(), &[])).is_empty());
    assert!(waiting(&db).is_empty());
}

#[test]
fn an_idle_pane_with_a_pending_task_names_the_oldest_once_per_turn() {
    let mut w = Watcher::default();
    let rows = [row(1, "7c2e91ab", "a", "pending", None), row(2, "9d01ffe2", "a", "pending", None)];
    let f = read(&mut w, &rows, &[pane_at("a", "idle", 3)]);
    assert_eq!(keys(&f), ["pending:a:5:7c2e91ab:3"]);
    assert_eq!(f.tell[0].text, "pane a a is idle: task 7c2e91ab is pending: skiff ledger send 7c2e91ab --enter");
    // Sent: the pane works, and the pending fact is no longer true.
    let rows = [row(1, "7c2e91ab", "a", "sent", None), row(2, "9d01ffe2", "a", "pending", None)];
    let f = read(&mut w, &rows, &[pane_at("a", "working", 3)]);
    assert!(keys(&f).is_empty() && !f.keep.iter().any(|k| k.starts_with("pending:")));
    // Its turn ended: the next pending task, for the new turn.
    assert_eq!(keys(&read(&mut w, &rows, &[pane_at("a", "idle", 4)])), ["pending:a:5:9d01ffe2:4"]);
    // Exit and gone win over a pending task.
    let mut exited = pane_at("a", "idle", 4);
    exited.agent_exit = Some(1);
    assert_eq!(keys(&read(&mut w, &rows, &[exited])), ["exited:a:5"]);
    assert_eq!(keys(&read(&mut w, &rows, &[])), ["gone:a"]);
}

/// A pane that goes idle from a prompt is told, though no turn ended: the
/// person turned the prompt down, and the pane can take the next step.
#[test]
fn a_pane_that_goes_idle_from_a_prompt_is_told() {
    let mut w = Watcher::default();
    let mut db = outbox();
    let rows = [row(1, "u1", "a", "sent", None)];
    sync(&mut db, &read(&mut w, &rows, &[pane_at("a", "idle", 1)]));
    let f = read(&mut w, &rows, &[pane_at("a", "waiting", 1)]);
    assert_eq!((keys(&f).len(), f.waits.clone()), (0, vec![("a".to_string(), "a".to_string())]));
    assert!(sync(&mut db, &f).is_empty());
    let f = read(&mut w, &rows, &[pane_at("a", "idle", 1)]);
    assert_eq!(sync(&mut db, &f), ["after-prompt:a:5:1"]);
    // At work again, the prompt is history.
    read(&mut w, &rows, &[pane_at("a", "working", 1)]);
    assert_eq!(keys(&read(&mut w, &rows, &[pane_at("a", "idle", 2)])), ["turn:a:5:2"]);
}

/// A pane whose open tasks are all sent in one plan gives no fact of its
/// own. The plan gives one when every such task ended; a pending or a
/// waiting task does not hold it, and the line names them.
#[test]
fn a_plan_gives_one_fact_when_every_task_ended() {
    let task = |id, uid: &str, pane: &str, state: &str| {
        let mut r = row(id, uid, pane, state, None);
        r.parent = Some("p1".into());
        r
    };
    let mut w = Watcher::default();
    let plan = [task(1, "u1", "a", "sent"), task(2, "u2", "b", "sent"), task(3, "u3", "c", "pending")];
    let read = |w: &mut Watcher, all: &[SessionInfo]| w.facts(&plan, &[], &[], &plan, &[], all, &["skipper"]);
    // One ended, one at work: held.
    let f = read(&mut w, &[pane_at("a", "idle", 1), pane_at("b", "working", 0), pane_at("c", "idle", 0)]);
    assert_eq!(keys(&f), ["pending:c:5:u3:0"]);
    // Both ended: one fact for the plan, and it names the pending task.
    let f = read(&mut w, &[pane_at("a", "idle", 1), pane_at("b", "idle", 1), pane_at("c", "idle", 0)]);
    assert_eq!(keys(&f), ["pending:c:5:u3:0", "plan:p1:2of2:pu3:w:turn:a:5:1+turn:b:5:1"]);
    assert_eq!(
        f.tell[1].text,
        "plan p1: 2 of 2 sent tasks ended: pane a a, pane b b; 1 pending: u3. Read the results, mark each pane seen and set each ended task done. Send each pending task when it is ready."
    );
    // A task that waits for the person does not hold the plan either.
    let f = read(&mut w, &[pane_at("a", "idle", 1), pane_at("b", "waiting", 0), pane_at("c", "idle", 0)]);
    assert!(f.tell.iter().any(|f| f.text.starts_with("plan p1: 1 of 2 sent tasks ended: pane a a; 1 waiting: u2; 1 pending: u3.")), "{:?}", f.tell);
}

/// Admiral hears when a Skipper with hand-offs at work exits, restarts or
/// waits. Its idle is not told.
#[test]
fn a_skipper_tells_its_exit_its_restart_and_its_wait() {
    let mut h = row(1, "h1", "s1", "sent", Some(5));
    h.kind = "handoff".into();
    h.project = "gesher".into();
    let skipper = |state: &str| {
        let mut s = born(info("s1", state, false), 5);
        s.skipper = Some("gesher".into());
        s.name = Some("gesher Skipper".into());
        s
    };
    let read = |all: &[SessionInfo]| Watcher::default().facts(std::slice::from_ref(&h), &[], &[], &[], &[], all, &["skipper", "s1"]);
    assert!(keys(&read(&[skipper("idle")])).is_empty());
    assert!(keys(&read(&[skipper("working")])).is_empty());
    let f = read(&[skipper("waiting")]);
    assert_eq!(keys(&f), ["skipper-waits:s1:5"]);
    assert_eq!(f.tell[0].text, "The gesher Skipper is waiting: hand-off h1 is open. Tell the person it needs them in its pane.");
    let mut gone = skipper("idle");
    gone.agent_exit = Some(0);
    let f = read(&[gone]);
    assert_eq!(keys(&f), ["skipper-exited:s1:5"]);
    assert_eq!(
        f.tell[0].text,
        "The gesher Skipper exited: hand-off h1 is open. Tell the person. Start it again with skiff skipper --project gesher --no-attach, then resend it with skiff ledger send h1 --enter."
    );
}

/// The facts of the ledger alone: a task skiff closed for a gone pane, and
/// a hand-off whose tasks are all done, each to its own Skipper.
#[test]
fn closed_tasks_and_ready_hand_offs_are_facts() {
    let mut a = row(1, "u1", "gone1", "done", None);
    a.gone_at = Some("t".into());
    let mut b = row(2, "u2", "gone1", "done", None);
    b.gone_at = Some("t".into());
    let f = Watcher::default().facts(&[], &[a, b], &[], &[], &[], &[], &[]);
    assert_eq!(keys(&f), ["closed:gone1:u1+u2"]);
    assert_eq!(f.tell[0].text, "pane gone1 is gone: tasks u1, u2 are done with it. Tell the person, then run skiff ledger report u1 u2.");
    let mut h = row(3, "h1", "s1", "sent", None);
    h.kind = "handoff".into();
    h.project = "gesher".into();
    h.owner = "grand".into();
    h.result_path = Some("r.md".into());
    let ready = [ledger::Ready { row: h, outcomes: vec![("succeeded", 2), ("failed", 1)] }];
    let all = [info("g", "idle", false), {
        let mut s = info("s1", "idle", false);
        s.skipper = Some("gesher".into());
        s
    }];
    let all = [SessionInfo { coordinator: true, ..all[0].clone() }, all[1].clone()];
    let mut ws = Watchers::default();
    let out = route(&mut ws, &targets(&all), &[], &[], &[], &[], &ready, &all);
    let of = |owner: &str| out.iter().find(|(o, _)| o == owner).map(|(_, f)| keys(f)).unwrap();
    assert!(of("grand").is_empty(), "the grand Skipper hears of the report, not of the wait");
    assert_eq!(of("gesher"), ["ready:h1"]);
    let text = &out.iter().find(|(o, _)| o == "gesher").unwrap().1.tell[0].text;
    assert_eq!(text, "hand-off h1: every task is done (2 succeeded, 1 failed). Write your result to r.md, and say which did not succeed and why, then run skiff ledger update h1 --state done --result r.md");
}

/// #305: a message goes only while the Skipper is idle, the person has no
/// draft in its pane and has not typed there for 5 s. skiffd says all
/// three, for any program. A draft has no expiry.
#[test]
fn a_message_waits_for_the_person() {
    let mut s = info("s", "idle", false);
    s.foreground_program = Some("claude".into());
    let t0 = 1_000_000;
    assert_eq!(hold(&s, t0), None);
    s.last_person_input_at = Some(t0);
    assert!(hold(&s, t0 + 4_999).is_some_and(|w| w.contains("typed")));
    assert_eq!(hold(&s, t0 + 5_000), None);
    s.draft = true;
    assert!(hold(&s, t0 + 3_600_000).is_some_and(|w| w.contains("draft")), "a draft expired");
    s.draft = false;
    // Any program that takes text, not only an agent Skiff knows.
    s.foreground_program = Some("my-agent".into());
    assert_eq!(hold(&s, t0 + 5_000), None);
    s.foreground_program = Some("bash".into());
    assert!(hold(&s, t0 + 5_000).is_some_and(|w| w.contains("shell")));
    s.foreground_program = Some("claude".into());
    s.turn.open = true;
    assert!(hold(&s, t0 + 5_000).is_some_and(|w| w.contains("turn")));
    s.turn.open = false;
    s.state = SessionState::Working;
    assert_eq!(hold(&s, t0 + 5_000).as_deref(), Some("it works"));
}

/// The rows that wait go in as one message: one line for one row, a
/// `[watch]` line and a bullet each for more. A control character never
/// adds a line. Past the cap the rest waits for the next message.
#[test]
fn the_rows_that_wait_make_one_message() {
    assert_eq!(message(&["pane a 1 is idle. Read it."]), ("[watch] pane a 1 is idle. Read it.".to_string(), 1));
    let (text, n) = message(&["pane a 1 is idle.", "hand-off u1 is ready", "name with\na break\x1b[31m"]);
    assert_eq!(n, 3);
    assert_eq!(text, "[watch]\n- pane a 1 is idle.\n- hand-off u1 is ready\n- name with\\na break\\u{1b}[31m");
    let many: Vec<String> = (0..100).map(|i| format!("row {i}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let (text, n) = message(&refs);
    assert_eq!((text.lines().count(), n), (MAX_LINES, MAX_LINES - 1));
    let long = "x".repeat(3000);
    let (text, n) = message(&[&long, &long, "short"]);
    assert!(n == 1 && text.len() <= MAX_BYTES, "{n} {}", text.len());
}

/// The one-time lines of a run.
#[test]
fn the_unreported_count_and_a_fleet_change_are_told_once_per_run() {
    let mut w = Watcher::default();
    assert_eq!(w.count_unreported(2).as_deref(), Some("2 done tasks not reported: skiff ledger ls --unreported"));
    assert_eq!(w.count_unreported(3), None);
    assert_eq!(Watcher::default().count_unreported(0), None);
    let mut w = Watcher::default();
    assert_eq!(w.fleet_is("Harbor", vec!["a".into()]), None);
    assert_eq!(w.fleet_is("Harbor", vec!["a".into(), "b".into()]).as_deref(), Some("Harbor changed: b joined. Read SKIPPER.md again."));
    assert_eq!(w.fleet_is("Harbor", vec!["a".into(), "b".into()]), None);
}

/// A message that started no turn is not typed again and shows as a
/// failure; one whose paste did not show waits; one taken clears it.
#[test]
fn deliveries_set_and_clear_the_failure() {
    let mut w = Watcher::default();
    w.after_delivery(Delivery::Refused, "x");
    assert!(w.failure.is_none());
    w.after_delivery(Delivery::Unseen, "x");
    assert_eq!(w.failure.as_ref().unwrap().kind, "undelivered");
    w.after_delivery(Delivery::Taken, "x");
    assert!(w.failure.is_none());
    w.after_delivery(Delivery::NoTurn, "x");
    assert_eq!(w.failure.as_ref().unwrap().kind, "undelivered");
    for _ in 0..LEDGER_FAILS {
        w.after_ledger(Err("busy"));
    }
    assert_eq!(w.failure.as_ref().unwrap().kind, "undelivered", "a ledger failure replaced another");
}


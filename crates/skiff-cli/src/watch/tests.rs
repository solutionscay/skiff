//! The watcher's tests, on fake session lists and ledger rows; `row` also serves `sessions`' tests.

use std::collections::HashSet;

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
    // Claude Code in 40 columns: the count and the session's name in the top
    // border, and a pasted rule in the box.
    let named = "──────────────────── a longer demo name ─";
    assert_eq!(found(&["done.", named, "❯", &rule, "  ? for shortcuts"], "claude"), Some(2..3));
    let counted = "─── ↑ 14 more ────────────── demo name ─";
    let pasted = format!("  {}", "─".repeat(36));
    assert_eq!(found(&["done.", counted, "  one", &pasted, "  two", &rule], "claude"), Some(2..5));
    // A scrolled box of 17 rows in a pane of 44.
    let mut tall = vec![""; 24];
    tall.push(counted);
    tall.extend(["  text"; 17]);
    tall.extend([rule.as_str(), "  ? for shortcuts"]);
    assert_eq!(found(&tall, "claude"), Some(25..42));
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
    ledger::outbox::sync(db, "grand", &tell, &f.keep, &f.retired).unwrap()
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

/// A fact told again at each step keeps its row and takes no new id: the
/// next new fact has the next id.
#[test]
fn a_fact_told_again_takes_no_id() {
    let mut db = outbox();
    let fact = |k: &str| vec![(k.to_string(), format!("{k} text"))];
    let keep = std::collections::HashSet::new();
    for _ in 0..3 {
        ledger::outbox::sync(&mut db, "grand", &fact("a"), &keep, &HashSet::new()).unwrap();
    }
    let both = [fact("a"), fact("b")].concat();
    assert_eq!(ledger::outbox::sync(&mut db, "grand", &both, &keep, &HashSet::new()).unwrap(), ["b"]);
    let ids: Vec<i64> = db.prepare("SELECT id FROM outbox ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(ids, [ids[0], ids[0] + 1]);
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
    assert_eq!(waiting(&db), ["pane a a is idle. Read it, then run skiff seen a."]);
    // The Skipper is busy for an hour: every read gives the same row.
    for _ in 0..3 {
        assert!(sync(&mut db, &read(&mut w, &rows, &idle)).is_empty());
    }
    assert_eq!(waiting(&db).len(), 1);
    // A new watcher (a build, a crash) before the delivery: the row still waits.
    let mut w = Watcher::default();
    assert!(sync(&mut db, &read(&mut w, &rows, &idle)).is_empty());
    let ids: Vec<i64> = ledger::outbox::waiting(&db, "grand").unwrap().iter().map(|e| e.id).collect();
    ledger::outbox::delivered(&mut db, "grand", &ids, Some(5)).unwrap();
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
    assert_eq!(waiting(&db), ["pane a a failed. Read it, then run skiff seen a."]);
    // The task is closed: its fact is no longer true, and its row goes.
    assert!(sync(&mut db, &read(&mut w, &[], &[pane_at("a", "idle", 2)])).is_empty());
    assert!(waiting(&db).is_empty());
}

#[test]
fn seen_clears_a_delivered_idle_notice_before_the_watcher_catches_up() {
    use ledger::outbox;

    let mut db = outbox();
    let mut w = Watcher::default();
    let rows = [row(1, "u1", "a", "sent", None)];
    let idle = [pane_at("a", "idle", 9)];
    sync(&mut db, &read(&mut w, &rows, &idle));
    let id = outbox::waiting(&db, "grand").unwrap()[0].id;
    outbox::delivered(&mut db, "grand", &[id], Some(5)).unwrap();

    // The pane finished another turn before the watcher read the ledger.
    let observed = pane_at("a", "idle", 10);
    outbox::seen(&db, &observed).unwrap();
    assert!(outbox::open_notices(&db, "grand").unwrap().is_empty());
    // A delayed sample cannot reopen the notice or clear a later one.
    sync(&mut db, &read(&mut w, &rows, &idle));
    assert!(outbox::open_notices(&db, "grand").unwrap().is_empty());
    sync(&mut db, &read(&mut w, &rows, &[pane_at("a", "idle", 11)]));
    outbox::seen(&db, &observed).unwrap();
    assert_eq!(outbox::open_notices(&db, "grand").unwrap().len(), 1);
}

#[test]
fn seen_and_resumed_work_each_stop_idle_repeats() {
    use ledger::outbox;

    let rows = [row(1, "u1", "a", "sent", None)];
    for seen_first in [true, false] {
        let mut db = outbox();
        let mut w = Watcher::default();
        let idle = [pane_at("a", "idle", 1)];
        sync(&mut db, &read(&mut w, &rows, &idle));
        let id = outbox::waiting(&db, "grand").unwrap()[0].id;
        outbox::delivered(&mut db, "grand", &[id], Some(5)).unwrap();
        outbox::schedule(&db, "grand", 1).unwrap();
        assert_eq!(outbox::due(&db, "grand", i64::MAX).unwrap().len(), 1);

        let mut working = pane_at("a", "working", 1);
        working.turn.open = true;
        for seen in [seen_first, !seen_first] {
            if seen {
                outbox::seen(&db, &working).unwrap();
            } else {
                sync(&mut db, &read(&mut w, &rows, std::slice::from_ref(&working)));
            }
            assert!(outbox::open_notices(&db, "grand").unwrap().is_empty());
            assert!(outbox::due(&db, "grand", i64::MAX).unwrap().is_empty());
        }
        assert!(sync(&mut db, &read(&mut w, &rows, &idle)).is_empty());
        assert!(waiting(&db).is_empty());
    }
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
    let id = ledger::outbox::waiting(&db, "grand").unwrap()[0].id;
    ledger::outbox::delivered(&mut db, "grand", &[id], Some(5)).unwrap();
    let mut w = Watcher::default();
    assert!(sync(&mut db, &read(&mut w, &rows, &[pane_at("a", "idle", 1)])).is_empty());
    assert!(waiting(&db).is_empty());
    assert_eq!(ledger::outbox::open_notices(&db, "grand").unwrap()[0].id, id);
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
        "The gesher Skipper exited: hand-off h1 is open. Tell the person. Do not start it: the person does, with skiff skipper --project gesher, or your next hand-off does. After that, resend it with skiff ledger send h1 --enter."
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
    assert_eq!(message(&[(7, "pane a 1 is idle. Read it.")], &[]), ("[watch] pane a 1 is idle. Read it. (notice 7)".to_string(), 1, 0));
    let (text, n, _) = message(&[(1, "pane a 1 is idle."), (2, "hand-off u1 is ready"), (3, "name with\na break\x1b[31m")], &[]);
    assert_eq!(n, 3);
    assert_eq!(text, "[watch]\n- pane a 1 is idle. (notice 1)\n- hand-off u1 is ready (notice 2)\n- name with\\na break\\u{1b}[31m (notice 3)");
    // A delivered notice that is not processed goes under "Still open".
    assert_eq!(message(&[], &[(4, "pane b 2 is idle.")]), ("[watch] Still open: pane b 2 is idle. (notice 4)".to_string(), 0, 1));
    let (text, n, m) = message(&[(5, "new")], &[(4, "old")]);
    assert_eq!((text.as_str(), n, m), ("[watch]\n- new (notice 5)\nStill open:\n- old (notice 4)", 1, 1));
    let many: Vec<String> = (0..100).map(|i| format!("row {i}")).collect();
    let refs: Vec<(i64, &str)> = many.iter().enumerate().map(|(i, t)| (i as i64, t.as_str())).collect();
    let (text, n, _) = message(&refs, &[]);
    assert_eq!((text.lines().count(), n), (MAX_LINES, MAX_LINES - 1));
    let long = "x".repeat(3000);
    let (text, n, _) = message(&[(1, &long), (2, &long), (3, "short")], &[]);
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


/// The times of a notice that the Skipper took and did not act on (#320).
fn times(db: &rusqlite::Connection, id: i64) -> (Option<i64>, Option<i64>) {
    db.query_row("SELECT repeats, next_at FROM outbox WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

#[test]
fn a_watcher_interrupted_during_a_paste_leaves_the_notice_for_the_inbox() {
    use ledger::outbox;

    let mut db = outbox();
    let owner = "grand";
    let rows = [row(1, "u1", "a", "sent", None)];
    let idle = [pane_at("a", "idle", 1)];
    sync(&mut db, &read(&mut Watcher::default(), &rows, &idle));
    let batch = outbox::waiting(&db, owner).unwrap();
    let id = batch[0].id;
    assert!(outbox::claim(&mut db, owner, &batch, &[], 0).unwrap());
    outbox::release(&mut db, owner, &[id]).unwrap();
    assert_eq!(outbox::waiting(&db, owner).unwrap(), batch);

    // Kill after the terminal accepted the line but before settlement.
    assert!(outbox::claim(&mut db, owner, &batch, &[], 0).unwrap());
    sync(&mut db, &read(&mut Watcher::default(), &rows, &idle));
    assert!(outbox::waiting(&db, owner).unwrap().is_empty());
    assert_eq!(outbox::open_notices(&db, owner).unwrap()[0].id, id);
    outbox::delivered(&mut db, owner, &[id], Some(5)).unwrap();
    assert!(!outbox::claim(&mut db, owner, &batch, &[], 0).unwrap());
    outbox::schedule(&db, owner, 1).unwrap();
    let again = outbox::due(&db, owner, i64::MAX).unwrap();
    assert_eq!(again, batch);
    assert!(outbox::claim(&mut db, owner, &[], &again, i64::MAX).unwrap());
    assert!(outbox::due(&db, owner, i64::MAX).unwrap().is_empty());
    outbox::settle(&mut db, owner, &[id], Some(5), true).unwrap();
    assert_eq!(times(&db, id), (Some(1), None));
}

/// A delivered notice that is not processed comes again 3 times, 2, 4 and 8
/// minutes after the Skipper's turn ended, and then the person is told once
/// (#320). An ack stops the repeats. A fact that is no longer true goes
/// with no ack.
#[test]
fn a_delivered_notice_repeats_three_times_and_then_escalates() {
    use ledger::outbox;
    const MIN: i64 = 60_000;
    let mut db = outbox();
    let tell = [("turn:a:5:1".to_string(), "pane a is idle.".to_string())];
    let keep = HashSet::from(["turn:a:5:1".to_string()]);
    outbox::sync(&mut db, "grand", &tell, &keep, &HashSet::new()).unwrap();
    let id = outbox::waiting(&db, "grand").unwrap()[0].id;
    outbox::delivered(&mut db, "grand", &[id], Some(5)).unwrap();
    // The turn that took it ends far in the future of the row's own clock,
    // so the test's times are the turn's.
    let end = skiff_core::session::now_ms() as i64 + 1000 * MIN;
    let mut ended = end;
    for (n, gap) in [(0, 2 * MIN), (1, 4 * MIN), (2, 8 * MIN)] {
        // While the Skipper works, no time is set and nothing is due.
        assert!(outbox::due(&db, "grand", i64::MAX).unwrap().is_empty(), "repeat {n}");
        outbox::schedule(&db, "grand", ended).unwrap();
        assert_eq!(times(&db, id).1, Some(ended + gap), "repeat {n}");
        assert!(outbox::due(&db, "grand", ended + gap - 1).unwrap().is_empty());
        assert!(outbox::to_escalate(&db, "grand", ended + gap).unwrap().is_empty());
        let due = outbox::due(&db, "grand", ended + gap).unwrap();
        assert_eq!(due.iter().map(|e| e.id).collect::<Vec<_>>(), [id]);
        // It goes in again, and the turn it starts ends a minute later.
        outbox::delivered(&mut db, "grand", &[id], Some(5)).unwrap();
        assert_eq!(times(&db, id), (Some(n + 1), None));
        ended += gap + MIN;
    }
    // After the third repeat's turn: no fourth repeat, and the person is told.
    outbox::schedule(&db, "grand", ended).unwrap();
    assert!(outbox::due(&db, "grand", i64::MAX).unwrap().is_empty());
    let told = outbox::to_escalate(&db, "grand", ended).unwrap();
    assert_eq!(told.iter().map(|e| e.id).collect::<Vec<_>>(), [id]);
    outbox::escalated(&db, &[id]).unwrap();
    assert!(outbox::to_escalate(&db, "grand", i64::MAX).unwrap().is_empty(), "told once");
    let open = outbox::open_notices(&db, "grand").unwrap();
    assert!(open.len() == 1 && open[0].escalated && open[0].delivered);
    // The fact is no longer true: the notice goes, with no ack.
    outbox::sync(&mut db, "grand", &[], &HashSet::new(), &HashSet::new()).unwrap();
    assert!(outbox::open_notices(&db, "grand").unwrap().is_empty());

    // An ack stops the repeats, and the fact is not told again while true.
    outbox::sync(&mut db, "grand", &tell, &keep, &HashSet::new()).unwrap();
    let id = outbox::waiting(&db, "grand").unwrap()[0].id;
    outbox::delivered(&mut db, "grand", &[id], Some(5)).unwrap();
    outbox::schedule(&db, "grand", end).unwrap();
    assert_eq!(outbox::ack(&mut db, "project:web", &[id]).unwrap(), [id], "another Skipper's notice");
    assert!(outbox::ack(&mut db, "grand", &[id]).unwrap().is_empty());
    assert!(outbox::due(&db, "grand", i64::MAX).unwrap().is_empty());
    assert!(outbox::to_escalate(&db, "grand", i64::MAX).unwrap().is_empty());
    assert!(outbox::sync(&mut db, "grand", &tell, &keep, &HashSet::new()).unwrap().is_empty());
    assert!(waiting(&db).is_empty());
    assert_eq!(outbox::ack(&mut db, "grand", &[id]).unwrap(), [id], "processed already");
}

/// A notice that cannot be delivered for 10 minutes is told to the person
/// once, and stays queued (#320).
#[test]
fn a_notice_held_for_ten_minutes_escalates() {
    use ledger::outbox;
    let mut db = outbox();
    outbox::note(&db, "grand", "task u1 could not be sent").unwrap();
    outbox::sync(&mut db, "grand", &[("gone:a".to_string(), "pane a is gone".to_string())], &HashSet::from(["gone:a".to_string()]), &HashSet::new()).unwrap();
    assert!(outbox::to_escalate(&db, "grand", 0).unwrap().is_empty());
    db.execute("UPDATE outbox SET at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-601 seconds')", []).unwrap();
    let rows = outbox::to_escalate(&db, "grand", 0).unwrap();
    assert_eq!(rows.len(), 2);
    outbox::escalated(&db, &rows.iter().map(|r| r.id).collect::<Vec<_>>()).unwrap();
    assert!(outbox::to_escalate(&db, "grand", 0).unwrap().is_empty());
    assert_eq!(waiting(&db).len(), 2, "they still wait for the pane");
}

/// A Skipper whose session started again (a new generation) gets its
/// delivered notices again, once, and one recovery notice. A watcher that
/// starts again, and a second start of the same generation, add nothing
/// (#320).
#[test]
fn a_new_generation_requeues_delivered_notices_once() {
    use ledger::outbox;
    let mut db = outbox();
    let tell = [("turn:a:5:1".to_string(), "pane a is idle.".to_string())];
    let keep = HashSet::from(["turn:a:5:1".to_string()]);
    outbox::sync(&mut db, "grand", &tell, &keep, &HashSet::new()).unwrap();
    let id = outbox::waiting(&db, "grand").unwrap()[0].id;
    outbox::delivered(&mut db, "grand", &[id], Some(100)).unwrap();
    db.execute("UPDATE outbox SET at = datetime('now','-601 seconds'), repeats = 3", []).unwrap();
    outbox::escalated(&db, &[id]).unwrap();
    assert!(outbox::overdue(&db, "grand").unwrap().is_some());
    // The same generation, as after a watcher restart or a daemon reload.
    assert_eq!(outbox::requeue(&db, "grand", 100).unwrap(), 0);
    assert!(waiting(&db).is_empty());
    // A new generation: it waits again, with its repeats from zero.
    assert_eq!(outbox::requeue(&db, "grand", 200).unwrap(), 1);
    assert_eq!(waiting(&db), ["pane a is idle."]);
    assert_eq!(times(&db, id), (None, None));
    assert!(outbox::overdue(&db, "grand").unwrap().is_none());
    assert!(outbox::to_escalate(&db, "grand", 0).unwrap().is_empty());
    assert_eq!(outbox::requeue(&db, "grand", 200).unwrap(), 0);
    // The recovery row: none, then one that waits, then told; never a second.
    assert_eq!(outbox::recovery(&db, "grand", 200).unwrap(), None);
    outbox::add_recovery(&mut db, "grand", 200, Some("This session started again.")).unwrap();
    assert_eq!(outbox::recovery(&db, "grand", 200).unwrap(), Some(true));
    let rid = outbox::waiting(&db, "grand").unwrap().iter().find(|e| e.key.as_deref() == Some("recovery:200")).unwrap().id;
    outbox::delivered(&mut db, "grand", &[rid, id], Some(200)).unwrap();
    assert_eq!(outbox::recovery(&db, "grand", 200).unwrap(), Some(false));
    assert_eq!(outbox::requeue(&db, "grand", 200).unwrap(), 0);
    // The next generation with nothing open: a row that tells nothing.
    outbox::ack(&mut db, "grand", &[rid, id]).unwrap();
    outbox::add_recovery(&mut db, "grand", 300, None).unwrap();
    assert_eq!(outbox::recovery(&db, "grand", 300).unwrap(), Some(false));
    assert_eq!(outbox::recovery(&db, "grand", 200).unwrap(), None, "the older row is gone");
    assert!(outbox::open_notices(&db, "grand").unwrap().is_empty());
}

/// A skiffd reload, a handover and an update keep the Skipper's session and
/// its generation. A Skipper with open work and no recovery row, as after
/// an update from a Skiff that kept none, did not start again: it gets no
/// recovery notice, at the first step and at each later one (#344).
#[test]
fn a_reload_or_an_update_sends_no_recovery_notice() {
    let mut db = outbox();
    let skipper = born(info("sk", "idle", false), 100);
    let open = [row(1, "u1", "a", "sent", None)];
    let all = [pane_at("a", "working", 0)];
    for _ in 0..2 {
        assert_eq!(recover(&mut db, "grand", &skipper, &open, &[], &all).unwrap(), Some(("recovery:100".to_string(), None)));
        assert!(ledger::outbox::open_notices(&db, "grand").unwrap().is_empty());
    }
}

/// A Skipper whose session has a new generation, after one of another
/// generation ran, started again: it gets the recovery notice with its
/// open work, once (#344).
#[test]
fn a_skipper_of_a_new_generation_still_gets_the_recovery_notice() {
    let mut db = outbox();
    let open = [row(1, "u1", "a", "sent", None)];
    let all = [pane_at("a", "working", 0)];
    recover(&mut db, "grand", &born(info("sk", "idle", false), 100), &open, &[], &all).unwrap();
    // A restore runs a new program under the old id: a new generation.
    let again = born(info("sk", "idle", false), 200);
    assert_eq!(recover(&mut db, "grand", &again, &open, &[], &all).unwrap(), Some(("recovery:200".to_string(), None)));
    let told = waiting(&db);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("This session started again, and what it knew is gone. Open work: task u1 is sent"), "{told:?}");
    // The next step of this generation adds no second notice.
    let (key, text) = recover(&mut db, "grand", &again, &open, &[], &all).unwrap().unwrap();
    assert_eq!((key.as_str(), text.as_deref()), ("recovery:200", Some(told[0].as_str())));
    assert_eq!(waiting(&db).len(), 1);
}

/// The recovery notice lists the open work from the rows of this step (#320).
#[test]
fn the_recovery_notice_lists_the_open_work() {
    let mut sent = row(1, "u1", "a", "sent", None);
    sent.parent = Some("p1".into());
    let mut waits = row(2, "u2", "b", "sent", None);
    waits.parent = Some("p1".into());
    let done = row(3, "u3", "c", "done", None);
    let all = [pane_at("a", "working", 0), pane_at("b", "waiting", 0)];
    let text = recovery_text(&[sent, waits, done], &[row(4, "h1", "d", "done", None)], &all, 2).unwrap();
    assert_eq!(
        text,
        "This session started again, and what it knew is gone. Open work: task u1 in p1 is sent: pane a a works; task u2 in p1 is sent: pane b b waits for the person; hand-off h1 is done and not reported. Read each row with skiff ledger show. 2 other notices are open: run skiff inbox. Then run skiff inbox ack with the id of this notice."
    );
    assert_eq!(recovery_text(&[row(3, "u3", "c", "done", None)], &[], &all, 0), None);
}

/// A ledger whose outbox comes from the released skiff gets the new
/// columns, and the released skiff's statements still run on it (#320).
#[test]
fn an_older_outbox_gets_the_columns_and_older_statements_still_run() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    // The table of skiff 2.3.3.
    db.execute_batch(
        "CREATE TABLE outbox (id INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT NOT NULL, key TEXT, text TEXT NOT NULL, at TEXT NOT NULL, delivered_at TEXT);
         CREATE UNIQUE INDEX outbox_key ON outbox(owner, key) WHERE key IS NOT NULL;
         INSERT INTO outbox (owner, key, text, at) VALUES ('grand', 'turn:a:5:1', 'old row', '2026-01-01T00:00:00Z');",
    )
    .unwrap();
    skiff_client::ledger::outbox_ready(&db).unwrap();
    skiff_client::ledger::outbox_ready(&db).unwrap();
    assert_eq!(waiting(&db), ["old row"]);
    // What 2.3.3 runs: its insert, its read and its delivery.
    db.execute("INSERT INTO outbox (owner, key, text, at) VALUES ('grand', NULL, 'a note', '2026-01-01T00:00:00Z')", []).unwrap();
    let n: i64 = db.query_row("SELECT count(*) FROM outbox WHERE owner = 'grand' AND delivered_at IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2);
    db.execute("UPDATE outbox SET delivered_at = '2026-01-01T00:00:01Z' WHERE key IS NOT NULL", []).unwrap();
    // A row the older watcher delivered has no generation: it is not queued again.
    assert_eq!(ledger::outbox::requeue(&db, "grand", 9).unwrap(), 0);
    assert_eq!(ledger::outbox::open_notices(&db, "grand").unwrap().len(), 2);
}

/// Exercise the real command, including preflight, the reader, registrations,
/// the two gated writes and repeat scheduling. Only the socket peer is fake.
#[tokio::test]
async fn overdue_on_the_watch_socket() {
    use clap::Parser;
    use ledger::outbox;
    use skiff_core::protocol::{Envelope, Event, Reply, Request, Response, WorkspaceLoad};
    use skiff_core::session::{Gate, WatchInfo};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    // Keep process-wide socket, config and ledger selection private to this test.
    if std::env::var_os("WATCH_TEST_CHILD").is_none() {
        let dir = std::env::temp_dir().join(format!("watch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "watch::tests::overdue_on_the_watch_socket", "--nocapture"])
            .current_dir(&dir).env_clear().env("WATCH_TEST_CHILD", "1")
            .env("HOME", &dir).env("TMPDIR", &dir).env("SKIFF_SOCKET", "private.sock")
            .env("SKIFF_LEDGER", dir.join("ledger.db")).status();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(result.unwrap().success());
        return;
    }

    assert_eq!(std::env::var("SKIFF_SOCKET").unwrap(), "private.sock");
    assert_eq!(ledger::path().unwrap(), std::env::current_dir().unwrap().join("ledger.db"));
    let listener = UnixListener::bind("private.sock").unwrap();
    let mut db = ledger::open_at(&ledger::path().unwrap()).unwrap();
    outbox::note(&db, "grand", "synthetic notice").unwrap();
    db.execute("UPDATE outbox SET at = datetime('now', '-601 seconds')", []).unwrap();
    let cli = crate::args::Cli::parse_from(["skiff", "watch", "synthetic", "--no-notify"]);
    let peer = async {
        let mut s = pane_at("synthetic", "idle", 0);
        s.coordinator = true;
        s.foreground_program = Some("claude".into());
        let mut screen = Vec::new();
        let mut step = 0;
        let mut alerts = Vec::new();
        let mut submits = Vec::new();
        let mut pastes = Vec::new();
        // CLI version check, watcher preflight, then follow().
        for connection in 0..3 {
            let mut socket = BufReader::new(listener.accept().await.unwrap().0);
            let mut line = String::new();
            loop {
                line.clear();
                if socket.read_line(&mut line).await.unwrap() == 0 { break }
                let Envelope { id, request } = serde_json::from_str(&line).unwrap();
                let mut event = None;
                let response = match request {
                    Request::Ping => Response::Pong {
                        protocol: skiff_core::PROTOCOL, version: skiff_core::VERSION.into(),
                        identity: None, features: vec![], debug: None, pid: None, reload_state: None,
                    },
                    Request::ListSessions => {
                        if connection == 2 {
                            step += 1;
                            if step == 5 || step == 13 {
                                assert!(s.watch.as_ref().unwrap().overdue.is_none());
                            }
                            s.draft = step == 1;
                            s.turn.open = step == 2;
                            s.state = match step {
                                2 => SessionState::Working,
                                3 => SessionState::Waiting,
                                _ => SessionState::Idle,
                            };
                            s.waiting_cause = (step == 3).then(|| "approval".into());
                            // Wake the next step without waiting for the two-second tick.
                            event = Some(Event::SessionUpdated { session: s.clone() });
                        }
                        match step {
                            5 => assert!(outbox::open_notices(&db, "grand").unwrap().is_empty()),
                            6 => {
                                db.execute("INSERT INTO tasks(uid,pane_id,task,sent_at,state,updated_at)
                                    VALUES ('unit','a','synthetic','','sent','')", []).unwrap();
                                // Already overdue, but ready on this very step.
                                db.execute("INSERT INTO outbox(owner,key,text,at) VALUES
                                    ('grand','turn:a:5:1','idle',datetime('now','-601 seconds'))", []).unwrap();
                            }
                            7..=9 => {
                                assert!(outbox::overdue(&db, "grand").unwrap().is_none());
                                db.execute("UPDATE outbox SET next_at = 0 WHERE key = 'turn:a:5:1'", []).unwrap();
                            }
                            12 => {
                                let n = &outbox::open_notices(&db, "grand").unwrap()[0];
                                assert!(n.delivered && n.escalated);
                                outbox::ack(&mut db, "grand", &[n.id]).unwrap();
                            }
                            _ => {}
                        }
                        let mut sessions = vec![s.clone()];
                        if step >= 6 {
                            sessions.push(pane_at("a", "idle", if step >= 13 { 2 } else { 1 }));
                        }
                        if step >= 16 { sessions.clear(); event = None; }
                        Response::Sessions { sessions, workspace_load: Some(WorkspaceLoad::Loaded) }
                    }
                    Request::Watching { session, failure, follows, overdue } => {
                        assert_eq!(session, s.id);
                        if let Some(item) = &overdue {
                            assert_eq!(item.count, 1);
                            if step == 1 { assert_eq!(follows, Some(vec![])); }
                            alerts.push((step, item.alert.clone().unwrap()));
                        }
                        s.watch = Some(WatchInfo { since: 1, pids: vec![], failure, follows, overdue });
                        Response::Ok
                    }
                    Request::Subscribe { session } => {
                        event = Some(Event::Snapshot { session, data: screen.clone(), cols: 180, rows: 24 });
                        Response::Ok
                    }
                    Request::Unsubscribe { .. } => Response::Ok,
                    Request::Submit { session, data, paste, enter, expect, gate } => {
                        assert_eq!(session, s.id);
                        assert_eq!(expect, s.input_gen);
                        assert!(!enter && !s.draft && s.state == SessionState::Idle);
                        if !paste && step == 13 {
                            // A prompt appears between the paste and Enter. The next
                            // idle snapshot must not cause a second paste or Enter.
                            s.state = SessionState::Waiting;
                            s.waiting_cause = Some("approval".into());
                            Response::Refused { why: s.refuses(gate).unwrap() }
                        } else {
                            assert_eq!(s.refuses(gate), None);
                            s.input_gen += 1;
                            if paste {
                                assert!(matches!(gate, Gate::Ready) && screen.is_empty());
                                pastes.push(step);
                                screen = data;
                            } else {
                                assert!(matches!(gate, Gate::NoPrompt) && !screen.is_empty());
                                assert_eq!(data, b"\r");
                                submits.push(step);
                                screen.clear();
                                event = Some(Event::State { session, state: SessionState::Working });
                            }
                            Response::Ok
                        }
                    }
                    other => panic!("unexpected watcher request {other:?}"),
                };
                let mut reply = serde_json::to_string(&Reply { id, response }).unwrap() + "\n";
                if let Some(e) = event { reply += &(serde_json::to_string(&e).unwrap() + "\n"); }
                socket.get_mut().write_all(reply.as_bytes()).await.unwrap();
                if step == 16 { break }
            }
        }
        assert_eq!(pastes, [4, 6, 7, 8, 9, 13]);
        assert_eq!(submits, [4, 6, 7, 8, 9]);
        assert!(outbox::waiting(&db, "grand").unwrap().is_empty());
        let held = outbox::open_notices(&db, "grand").unwrap();
        assert_eq!(held.len(), 1);
        assert!(!held[0].delivered);
        assert_eq!(alerts.iter().map(|a| a.0).collect::<Vec<_>>(), [1, 10]);
        assert!(alerts[0].1 < alerts[1].1);
        assert!(s.watch.unwrap().overdue.is_none());
    };
    tokio::time::timeout(Duration::from_secs(15), async {
        let (result, ()) = tokio::join!(crate::run(cli), peer);
        assert_eq!(result.unwrap(), 0);
    }).await.unwrap();
}

/// A schedule that does not report to Admiral: a step that goes well tells
/// nothing, and a step that fails is told as any other.
#[test]
fn a_quiet_step_is_told_only_when_it_fails() {
    let quiet: HashSet<String> = ["t1".to_string(), "h1".to_string()].into();
    let sent = row(1, "t1", "pane1", "sent", None);
    let mut handoff = row(2, "h1", "s1", "done", None);
    handoff.kind = "handoff".into();
    let facts = |all: &[SessionInfo], handed: &[ledger::Row]| {
        let (tasks, handed) = heard(std::slice::from_ref(&sent), handed, &quiet, all);
        Watcher::default().facts(&tasks, &[], &handed, &[], &[], all, &["skipper"]).tell
    };
    // Its pane is idle after its turn, and the Skipper finished the hand-off: no notice.
    assert!(facts(&[info("pane1", "idle", true)], std::slice::from_ref(&handoff)).is_empty());
    // The same rows of a schedule that reports are told.
    let (tasks, handed) = heard(std::slice::from_ref(&sent), std::slice::from_ref(&handoff), &HashSet::new(), &[info("pane1", "idle", true)]);
    assert_eq!((tasks.len(), handed.len()), (1, 1));
    // A turn that ended in an error, a pane that exited or is gone, and a hand-off that failed are told.
    let mut failed = info("pane1", "idle", true);
    failed.turn.end = Some("error".into());
    assert_eq!(facts(&[failed], &[]).len(), 1);
    assert_eq!(facts(&[info("pane1", "done", true)], &[]).len(), 1);
    assert_eq!(facts(&[], &[]).len(), 1);
    handoff.outcome = Some("failed".into());
    assert_eq!(facts(&[info("pane1", "idle", true)], &[handoff]).len(), 1);
}

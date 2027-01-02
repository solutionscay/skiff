//! Send task… and New session… of the apps. The `skiff` CLI of the Host does
//! the work, as the person at a shell does it: a session gets a ledger task
//! row, sent and confirmed (`ledger add --send --enter`); a Skipper gets a
//! hand-off (`ledger handoff`), which starts it when it does not run; a new
//! session of a task type gets its task as the first message (`new --task`).
//! So the Tasks list, the result folders and the watch notices are the same.
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use skiff_host_api::{TaskDelivery, TaskReport};

use crate::ledger::{Row, GRAND};

/// Where a task goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    /// A session, by its full id, at `generation`: the CLI sends to that
    /// session only, never to a name or a prefix.
    Session { id: String, generation: Option<i64> },
    /// A project or fleet Skipper, as `ledger handoff` names it: a project,
    /// `project:NAME` or `fleet:NAME`.
    Skipper(String),
    /// A pending task, sent again only while it goes to `pane`, at `generation`,
    /// with the text the caller shows.
    Task { uid: String, pane: String, generation: Option<i64> },
}

/// The person's open tasks that hold the session `pane`, as `ledger add
/// --send` counts them: sent or blocked tasks of Admiral's rows (the
/// person's rows are Admiral's). A hand-off and a schedule step hold nothing.
pub fn held<'a>(rows: &'a [Row], pane: &str) -> Vec<&'a Row> {
    let step = |r: &Row| {
        r.parent
            .as_deref()
            .is_some_and(|p| rows.iter().any(|h| h.uid == p && h.schedule.is_some()))
    };
    rows.iter()
        .filter(|r| {
            r.kind == "task"
                && r.owner == GRAND
                && matches!(r.state.as_str(), "sent" | "blocked")
                && r.pane_id.as_deref() == Some(pane)
                && !step(r)
        })
        .collect()
}

/// The CLI's arguments after `--socket S`, for a send of `to`. The task
/// text goes on stdin. `replace` only for a session or a pending task, with
/// `confirmed`: the uids the person chose to replace. `json`: the CLI takes
/// `--json` (see [`takes_json`]).
pub fn send_args(to: &To, replace: bool, confirmed: &[String], json: bool) -> Vec<String> {
    let mut args: Vec<String> = match to {
        To::Session { id, generation } => {
            let mut a: Vec<String> = ["ledger", "add", "--pane", id, "--task", "-", "--send", "--enter"].map(str::to_owned).to_vec();
            if let Some(g) = generation {
                a.push(format!("--expect-gen={g}"));
            }
            a
        }
        To::Skipper(scope) => ["ledger", "handoff", scope, "-", "--exact-session"].map(str::to_owned).to_vec(),
        To::Task { uid, pane, generation } => {
            let mut a: Vec<String> = ["ledger", "send", uid, "--enter", "--expect-pane", pane, "--expect-task", "-"].map(str::to_owned).to_vec();
            if let Some(g) = generation {
                a.push(format!("--expect-gen={g}"));
            }
            a
        }
    };
    if replace && !matches!(to, To::Skipper(_)) {
        args.push("--replace".into());
        if !confirmed.is_empty() {
            args.push(format!("--confirmed={}", confirmed.join(",")));
        }
    }
    if json {
        // The row's uid, pane and generation, and the reason of a refused
        // check, come back as one JSON line.
        args.push("--json".into());
    }
    args.push("--person".into());
    args
}

const EXACT_REQUIRED: &str = "the skiff CLI on this Host cannot check the exact session. Update Skiff on the Host. Nothing was sent";

/// Sends `task` to `to` with the CLI `cli` on the skiffd at `socket`.
pub fn send(cli: &Path, socket: &Path, to: &To, task: &str, replace: bool, confirmed: &[String]) -> TaskReport {
    if task.trim().is_empty() {
        return refused("the task is empty");
    }
    // Replace closes only tasks the person saw: it names them, always.
    if replace && confirmed.is_empty() {
        return refused("replace names the tasks it closes. Nothing was stopped or sent");
    }
    let bad = |v: &str| v.is_empty() || v.starts_with('-');
    let bad_target = match to {
        To::Session { id, .. } => bad(id),
        To::Skipper(v) => bad(v),
        To::Task { uid, pane, .. } => bad(uid) || bad(pane),
    };
    if bad_target || confirmed.iter().any(|u| u.is_empty() || u.contains([',', '-', ' '])) {
        return refused("the target is not valid");
    }
    let help = match to {
        To::Session { .. } => help_of(cli, &["ledger", "add"]),
        To::Skipper(_) => help_of(cli, &["ledger", "handoff"]),
        To::Task { .. } => help_of(cli, &["ledger", "send"]),
    };
    if matches!(to, To::Skipper(_)) && !help_names(&help, "--exact-session") {
        return refused(EXACT_REQUIRED);
    }
    // The first send goes to the picked session only. A CLI that cannot
    // check that, or a session with no start to check, sends nothing.
    if let To::Session { generation, .. } = to {
        if !help_names(&help, "--expect-gen") {
            return refused(EXACT_REQUIRED);
        }
        if generation.is_none() {
            return refused("the session has no start time to check. Nothing was sent");
        }
    }
    let json = help_names(&help, "--json");
    match run(cli, socket, &send_args(to, replace, confirmed, json), task) {
        Ok((code, out, err)) => {
            let mut r = send_report(code, &out, &err);
            if let To::Task { uid, pane, generation } = to {
                // The requested uid names the row: never one read from output.
                r.task = Some(uid.clone());
                r.pane = Some(pane.clone());
                r.generation = *generation;
            }
            r
        }
        Err(e) => refused(&e),
    }
}

/// Starts a session of the task type `kind` in `cwd`, a worktree folder on
/// the Host. With `task`, the agent gets it as its first message, as a
/// ledger task. The report names the session also when its task failed.
pub fn start(cli: &Path, socket: &Path, cwd: &Path, kind: &str, task: Option<&str>) -> TaskReport {
    if kind.is_empty() || kind.starts_with('-') {
        return refused(&format!("{kind} is not a task type"));
    }
    let mut args = vec!["new".to_owned(), "--type".into(), kind.into(), "--cwd".into(), cwd.display().to_string()];
    let text = task.map(str::trim).filter(|t| !t.is_empty());
    if text.is_some() {
        if !help_names(&help_of(cli, &["new"]), "--exact-session") {
            return refused(EXACT_REQUIRED);
        }
        args.extend(["--exact-session".into(), "--task".into(), "-".into(), "--person".into(), "--json".into()]);
    }
    let (code, out, err) = match run(cli, socket, &args, text.unwrap_or_default()) {
        Ok(r) => r,
        Err(e) => return refused(&e),
    };
    if text.is_none() {
        // No task: the new session's id is the only line.
        let id = out.lines().next().map(str::trim).filter(|l| !l.is_empty());
        return match id {
            Some(id) if code == 0 => TaskReport { session: Some(id.to_owned()), ..Default::default() },
            _ => refused(last_line(&err).unwrap_or("skiff new failed")),
        };
    }
    start_report(code, &out, &err)
}

/// The report of `new --task --json`: one document on stdout.
fn start_report(code: i32, out: &str, err: &str) -> TaskReport {
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(out) else {
        return refused(last_line(err).unwrap_or("skiff new failed"));
    };
    let session = doc["session"]["id"].as_str().map(str::to_owned);
    let task = doc["task"]["uid"].as_str().map(str::to_owned);
    let error = doc["error"].as_str().map(|e| e.trim_start_matches("skiff: ").to_owned());
    let mut r = report(code, err, task);
    r.session = session;
    r.changed = doc["reason"] == "changed";
    r.pane = doc["task"]["pane"].as_str().map(str::to_owned);
    r.generation = doc["task"]["generation"].as_i64();
    let delivery = conflict_delivery(&doc);
    if r.changed || delivery.is_some() {
        r.delivery = delivery.unwrap_or(r.delivery);
        r.error = error.or(r.error);
        return r;
    }
    if r.error.is_none() {
        r.error = error;
    }
    if let (Some(state), Some(_)) = (doc["task"]["state"].as_str(), &r.task) {
        r.delivery = match state {
            "sent" => TaskDelivery::Sent,
            "blocked" => TaskDelivery::Blocked,
            _ => TaskDelivery::Pending,
        };
    }
    r
}

// The pane received input even though the ledger update failed.
fn conflict_delivery(doc: &serde_json::Value) -> Option<TaskDelivery> {
    match doc["delivery"].as_str() {
        Some("sent") => Some(TaskDelivery::Sent),
        Some("blocked") => Some(TaskDelivery::Blocked),
        _ => None,
    }
}

fn refused(line: &str) -> TaskReport {
    TaskReport { error: Some(line.to_owned()), ..Default::default() }
}

/// The report of `ledger add`, `handoff` or `send`. Only the JSON line says
/// why a check refused: no text of stderr does.
/// The pane and generation the insert wrote; none without JSON (an older
/// CLI), and Send again stays off.
fn send_report(code: i32, out: &str, err: &str) -> TaskReport {
    let added = added_of(out);
    let changed = added.reason.as_deref() == Some("changed");
    let held = added.reason.as_deref() == Some("held");
    let mut r = report(code, err, added.uid);
    r.pane = added.pane;
    r.generation = added.generation;
    if let Some(delivery) = added.delivery {
        r.delivery = delivery;
        r.error = added.error.or(r.error);
    }
    r.changed = changed;
    r.held = held;
    r
}

fn help_of(cli: &Path, command: &[&str]) -> String {
    // No color: a forced color puts an escape before each option.
    Command::new(cli)
        .args(command).arg("--help")
        .env("NO_COLOR", "1")
        .env_remove("CLICOLOR_FORCE")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// True when an option line of `help` starts with the token `flag`.
fn help_names(help: &str, flag: &str) -> bool {
    help.lines().any(|l| l.split_whitespace().next() == Some(flag))
}

/// The row `ledger add --json` or `handoff --json` added: the last
/// stdout line, one JSON document. Without it (plain output), only the
/// uid on the line right after the `id N` line counts, if it is 8 hex
/// characters: no pane and no generation.
#[derive(Debug, Default, PartialEq)]
struct Added {
    uid: Option<String>,
    pane: Option<String>,
    generation: Option<i64>,
    reason: Option<String>,
    delivery: Option<TaskDelivery>,
    error: Option<String>,
}

fn added_of(out: &str) -> Added {
    let Some(doc) = out.lines().rev().map(str::trim).find(|l| !l.is_empty()).and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok()) else {
        return Added { uid: plain_uid(out), ..Added::default() };
    };
    let text = |k: &str| doc[k].as_str().filter(|v| !v.is_empty()).map(str::to_owned);
    Added { uid: text("uid"), pane: text("pane"), generation: doc["generation"].as_i64(), reason: text("reason"), delivery: conflict_delivery(&doc), error: text("error") }
}

/// The uid of plain `add` or `handoff` output: the line after `id N`. A
/// stop line before it, such as a session name, never counts.
fn plain_uid(out: &str) -> Option<String> {
    let lines: Vec<&str> = out.lines().collect();
    lines.windows(2).find_map(|w| {
        let id = w[0].strip_prefix("id ")?;
        let uid = w[1].strip_prefix("uid ")?;
        let ok = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && uid.len() == 8 && uid.bytes().all(|b| b.is_ascii_hexdigit());
        ok.then(|| uid.to_owned())
    })
}

/// What an exit code means for the person. 8 and 11: the text is in the
/// pane, and Skiff set the pane to need the person; the Tasks list shows
/// the task as blocked. A row that exists after any other end waits as
/// pending.
fn report(code: i32, err: &str, task: Option<String>) -> TaskReport {
    let delivery = match (code, &task) {
        (0, Some(_)) => TaskDelivery::Sent,
        (8 | 11, Some(_)) => TaskDelivery::Blocked,
        (_, Some(_)) => TaskDelivery::Pending,
        (0 | 8 | 11, None) => TaskDelivery::Sent,
        (_, None) => TaskDelivery::None,
    };
    let error = (!matches!(code, 0 | 8 | 11)).then(|| last_line(err).unwrap_or("the send failed").to_owned());
    TaskReport { task, delivery, error, ..Default::default() }
}

fn last_line(err: &str) -> Option<&str> {
    err.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.trim_start_matches("skiff: "))
}

fn run(cli: &Path, socket: &Path, args: &[String], stdin: &str) -> Result<(i32, String, String), String> {
    let mut child = Command::new(cli)
        .arg("--socket")
        .arg(socket)
        .args(args)
        .env_remove("SKIFF_SESSION")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run skiff: {e}"))?;
    if let Some(mut input) = child.stdin.take() {
        // A refusal before the read closes the pipe: the exit code says why.
        let _ = input.write_all(stdin.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| format!("cannot run skiff: {e}"))?;
    Ok((
        out.status.code().unwrap_or(1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(uid: &str, kind: &str, owner: &str, state: &str, pane: &str) -> Row {
        Row {
            id: 0,
            uid: uid.into(),
            kind: kind.into(),
            parent: None,
            pane_id: Some(pane.into()),
            pane_gen: None,
            project: String::new(),
            task: String::new(),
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
            owner: owner.into(),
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

    /// One session works on one task of the person's. A sent or blocked task
    /// refuses the send; only an explicit replace adds `--replace`, which
    /// interrupts the turn. A hand-off, another owner, a closed task and a
    /// schedule step hold nothing.
    #[test]
    fn a_held_session_refuses_unless_replace_is_asked() {
        let mut step = row("cc000003", "task", GRAND, "sent", "p1");
        step.parent = Some("run00001".into());
        let mut run = row("run00001", "task", GRAND, "done", "p1");
        run.schedule = Some("sch00001".into());
        let rows = vec![
            row("aa000001", "task", GRAND, "sent", "p1"),
            row("aa000002", "task", GRAND, "blocked", "p1"),
            row("bb000001", "task", GRAND, "done", "p1"),
            row("bb000002", "handoff", GRAND, "sent", "p1"),
            row("bb000003", "task", "acme", "sent", "p1"),
            row("bb000004", "task", GRAND, "sent", "p2"),
            step,
            run,
        ];
        let uids: Vec<&str> = held(&rows, "p1").iter().map(|r| r.uid.as_str()).collect();
        assert_eq!(uids, ["aa000001", "aa000002"]);
        assert!(held(&rows, "p3").is_empty());

        let to = To::Session { id: "p1".into(), generation: Some(3) };
        let confirmed = vec!["aa000001".to_owned(), "aa000002".to_owned()];
        assert!(!send_args(&to, false, &confirmed, true).iter().any(|a| a.starts_with("--replace") || a.starts_with("--confirmed")));
        let args = send_args(&to, true, &confirmed, true);
        assert!(args.contains(&"--replace".to_owned()));
        // The first send names the exact session: full id and generation.
        assert!(args.contains(&"--expect-gen=3".to_owned()));
        // Replace names every task the person saw, for the check under the pane lock.
        assert!(args.contains(&"--confirmed=aa000001,aa000002".to_owned()));
        // A hand-off never replaces.
        assert!(!send_args(&To::Skipper("acme".into()), true, &confirmed, true).contains(&"--replace".to_owned()));

        let held_line = "skiff: the pane holds bb000009 now, not the tasks confirmed (aa000001). Nothing was stopped or sent";
        let r = send_report(1, "{\"uid\":null,\"reason\":\"held\"}\n", held_line);
        assert!(r.held && r.delivery == TaskDelivery::None && r.error.is_some());
        assert_eq!(report(4, "skiff: a turn is open", Some("cc000001".into())).delivery, TaskDelivery::Pending);
        assert_eq!(report(11, "", Some("cc000001".into())).delivery, TaskDelivery::Blocked);
    }

    #[test]
    fn an_older_cli_cannot_start_or_hand_off_a_task() {
        let cli = Path::new("/nonexistent/skiff");
        let socket = Path::new("/nonexistent/sock");
        let handoff = send(cli, socket, &To::Skipper("app".into()), "work", false, &[]);
        let new = start(cli, socket, Path::new("."), "review", Some("work"));
        for r in [handoff, new] {
            assert_eq!(r.error.as_deref(), Some(EXACT_REQUIRED));
            assert!(r.session.is_none() && r.task.is_none());
        }
        assert_ne!(start(cli, socket, Path::new("."), "review", None).error.as_deref(), Some(EXACT_REQUIRED));
    }

    /// Replace never goes out without the tasks it closes, and Send again
    /// names the pane, generation and text the caller shows.
    #[test]
    fn replace_needs_its_tasks_and_send_again_its_row() {
        let r = send(Path::new("/nonexistent/skiff"), Path::new("/nonexistent/sock"), &To::Session { id: "p1".into(), generation: Some(3) }, "x", true, &[]);
        assert!(r.error.is_some() && r.delivery == TaskDelivery::None);
        let args = send_args(&To::Task { uid: "aa000001".into(), pane: "p1".into(), generation: Some(3) }, false, &[], true);
        assert!(args.windows(2).any(|w| w == ["--expect-pane", "p1"]));
        assert!(args.contains(&"--expect-gen=3".to_owned()));
        assert!(args.windows(2).any(|w| w == ["--expect-task", "-"]));
        // The probe takes the option token only, never a word in its text.
        assert!(help_names("Options:\n      --json    Print one JSON line last\n", "--json"));
        assert!(!help_names("      --person  as --json does\n  \u{1b}[1m--json\u{1b}[0m  x\n", "--json"));
        let r = send_report(1, "{\"uid\":null,\"code\":1,\"reason\":\"changed\"}\n", "skiff: task aa000001 changed since it was shown: it goes to p2");
        assert!(r.changed);
        let changed = r#"{"uid":"aa000001","code":1,"reason":"changed"}"#;
        assert!(send_report(1, changed, "").changed);
    }

    /// A start whose agent never got ready still names its session, so the
    /// dialog opens it in place of starting another.
    #[test]
    fn a_failed_start_keeps_its_session() {
        let out = r#"{"session":{"id":"s1"},"task":null,"code":1,"error":"skiff: the agent in session s1 was not ready"}"#;
        let r = start_report(1, out, "");
        assert_eq!(r.session.as_deref(), Some("s1"));
        assert_eq!((r.task, r.delivery), (None, TaskDelivery::None));
        assert!(r.error.is_some());
        let out = r#"{"session":{"id":"s2"},"task":{"uid":"dd000001","pane":"s2","generation":7,"state":"pending"},"code":4,"error":null}"#;
        let r = start_report(4, out, "skiff: task dd000001 stays pending");
        assert_eq!((r.session.as_deref(), r.task.as_deref(), r.delivery), (Some("s2"), Some("dd000001"), TaskDelivery::Pending));
        // The snapshot the insert wrote, not a later read.
        assert_eq!((r.pane.as_deref(), r.generation), (Some("s2"), Some(7)));
    }

    #[test]
    fn a_conflict_after_delivery_keeps_the_delivery_and_the_error() {
        let out = r#"{"uid":"aa000001","reason":"changed_after_delivery","delivery":"sent","error":"Row changed"}"#;
        let new = r#"{"session":{"id":"s1"},"task":{"uid":"aa000001","state":"pending"},"reason":"changed_after_delivery","delivery":"sent","error":"Row changed"}"#;
        for r in [send_report(1, out, ""), start_report(1, new, "")] {
            assert_eq!(r.delivery, TaskDelivery::Sent);
            assert_eq!(r.error.as_deref(), Some("Row changed"));
            assert!(!r.changed);
        }
    }

    /// A stopped session whose name starts with "pane " or "generation "
    /// leaves the snapshot as the insert wrote it: only the last JSON line
    /// counts. An older CLI gives the uid and no snapshot.
    #[test]
    fn a_session_name_never_becomes_the_snapshot() {
        let out = "pane x (ab12): the turn stopped (end: closed). The session runs.\ngeneration y (cd34): the session closed.\n{\"uid\":\"ee000001\",\"pane\":\"p9\",\"generation\":11,\"code\":0,\"error\":null}\n";
        assert_eq!(added_of(out), Added { uid: Some("ee000001".into()), pane: Some("p9".into()), generation: Some(11), ..Added::default() });
        let old = "id 4\nuid ee000001\nfolder /f\nresult /f/result.md\npane p9\ngeneration 11\n";
        assert_eq!(added_of(old), Added { uid: Some("ee000001".into()), ..Added::default() });
        let named = "uid x (ab12): the turn stopped (end: closed). The session runs.\nid 5\nuid ee000002\nfolder /f\n";
        assert_eq!(added_of(named).uid.as_deref(), Some("ee000002"));
        assert_eq!(added_of("id 5\nuid not-a-uid\n").uid, None);
    }

    /// Words in stderr never clear a pending task: a ledger folder named
    /// "since it was shown" is a path, not a refusal. Only the JSON reason of
    /// a refused check is.
    #[test]
    fn stderr_text_never_drops_the_pending_task() {
        let err = "folder /x/since it was shown/is gone. Nothing was stopped/aa000001\nskiff: pane evil is busy. Skiff does not type into a working session.\n";
        let out = "{\"uid\":\"aa000001\",\"pane\":\"p1\",\"generation\":3,\"code\":4,\"error\":null,\"reason\":null}\n";
        let r = send_report(4, out, err);
        assert!(!r.changed && !r.held);
        assert_eq!((r.task.as_deref(), r.delivery, r.pane.as_deref(), r.generation), (Some("aa000001"), TaskDelivery::Pending, Some("p1"), Some(3)));
        // An older CLI: no JSON, so no reason, whatever stderr says.
        assert!(!send_report(1, "", err).changed);
    }
}

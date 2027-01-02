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

use crate::ledger::{Row, GRAND};

/// Where a task goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    /// A session, by its full id.
    Session(String),
    /// A project or fleet Skipper, as `ledger handoff` names it: a project,
    /// `project:NAME` or `fleet:NAME`.
    Skipper(String),
}

/// Why nothing was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The session holds another task of the person's, sent or blocked. A
    /// send with `replace` closes that task as interrupted.
    Held(String),
    /// Any other refusal: the CLI's line.
    Refused(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Held(m) | Refusal::Refused(m) => f.write_str(m),
        }
    }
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
/// text goes on stdin. `replace` only for a session.
pub fn send_args(to: &To, replace: bool) -> Vec<String> {
    let mut args: Vec<String> = match to {
        To::Session(id) => ["ledger", "add", "--pane", id, "--task", "-", "--send", "--enter"]
            .map(str::to_owned)
            .to_vec(),
        To::Skipper(scope) => ["ledger", "handoff", scope, "-"].map(str::to_owned).to_vec(),
    };
    if replace && matches!(to, To::Session(_)) {
        args.push("--replace".into());
    }
    args.push("--person".into());
    args
}

/// Sends `task` to `to` with the CLI `cli` on the skiffd at `socket`.
pub fn send(cli: &Path, socket: &Path, to: &To, task: &str, replace: bool) -> Result<(), Refusal> {
    check_task(task)?;
    if let To::Skipper(scope) = to {
        if scope.is_empty() || scope.starts_with('-') {
            return Err(Refusal::Refused(format!("{scope} is not a Skipper")));
        }
    }
    let (code, _, err) = run(cli, socket, &send_args(to, replace), task)?;
    outcome(code, &err).map(|_| ())
}

/// Starts a session of the task type `kind` in `cwd`, a worktree folder on
/// the Host. With `task`, the agent gets it as its first message, as a
/// ledger task. Returns the new session's id.
pub fn start(cli: &Path, socket: &Path, cwd: &Path, kind: &str, task: Option<&str>) -> Result<String, Refusal> {
    if kind.is_empty() || kind.starts_with('-') {
        return Err(Refusal::Refused(format!("{kind} is not a task type")));
    }
    let mut args = vec!["new".to_owned(), "--type".into(), kind.into(), "--cwd".into(), cwd.display().to_string()];
    let text = task.map(str::trim).filter(|t| !t.is_empty());
    if let Some(t) = text {
        check_task(t)?;
        args.extend(["--task".into(), "-".into(), "--person".into()]);
    }
    let (code, out, err) = run(cli, socket, &args, text.unwrap_or_default())?;
    // The session's id is the first line, before the ledger's lines.
    let id = out.lines().next().map(str::trim).unwrap_or_default().to_owned();
    if id.is_empty() {
        return Err(Refusal::Refused(last_line(&err).unwrap_or("skiff new failed").to_owned()));
    }
    outcome(code, &err).map(|_| id)
}

fn check_task(task: &str) -> Result<(), Refusal> {
    if task.trim().is_empty() {
        return Err(Refusal::Refused("the task is empty".into()));
    }
    Ok(())
}

/// What an exit code means for the person. 8 and 11: the text is in the
/// pane, and Skiff set the pane to need the person; the Tasks list shows
/// the task as blocked. That is a send.
fn outcome(code: i32, err: &str) -> Result<(), Refusal> {
    if matches!(code, 0 | 8 | 11) {
        return Ok(());
    }
    let line = last_line(err).unwrap_or("the send failed").to_owned();
    if err.contains("the pane holds") {
        return Err(Refusal::Held(line));
    }
    Err(Refusal::Refused(line))
}

fn last_line(err: &str) -> Option<&str> {
    err.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.trim_start_matches("skiff: "))
}

fn run(cli: &Path, socket: &Path, args: &[String], stdin: &str) -> Result<(i32, String, String), Refusal> {
    let mut child = Command::new(cli)
        .arg("--socket")
        .arg(socket)
        .args(args)
        .env_remove("SKIFF_SESSION")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Refusal::Refused(format!("cannot run skiff: {e}")))?;
    if let Some(mut input) = child.stdin.take() {
        // A refusal before the read closes the pipe: the exit code says why.
        let _ = input.write_all(stdin.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| Refusal::Refused(format!("cannot run skiff: {e}")))?;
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

        let to = To::Session("p1".into());
        assert!(!send_args(&to, false).contains(&"--replace".to_owned()));
        assert!(send_args(&to, true).contains(&"--replace".to_owned()));
        // A hand-off never replaces.
        assert!(!send_args(&To::Skipper("acme".into()), true).contains(&"--replace".to_owned()));

        let held_line = "skiff: the pane holds task aa000001 (sent). Set it done first";
        assert!(matches!(outcome(1, held_line), Err(Refusal::Held(_))));
        assert!(matches!(outcome(4, "skiff: a turn is open"), Err(Refusal::Refused(_))));
        assert_eq!(outcome(11, ""), Ok(()));
    }
}

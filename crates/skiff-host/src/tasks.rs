//! `task_send@1`: Send task… and New session… of a client, done by this
//! Host's own `skiff` CLI, as the person at a shell does it. Each request
//! is an operation by the client's id: it runs once, in the background, and
//! the client reads its report with `task_status`. A repeat of a known id
//! starts nothing, so a lost reply cannot start a second session.
use std::{
    collections::HashMap,
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use skiff_client::send::{self, To};
use skiff_host_api::{Error, Request, Response, TaskOp, TaskReport, TaskTo};

use super::{known_worktree, Reach};

/// How long a finished operation stays readable.
const KEEP: Duration = Duration::from_secs(30 * 60);
/// At most this many operations are kept.
const MAX_OPS: usize = 256;

/// Each operation by id: when it started, and its report once it ended.
static OPS: LazyLock<Mutex<HashMap<String, (Instant, Option<TaskReport>)>>> = LazyLock::new(Mutex::default);

fn state(op: &str) -> Option<TaskOp> {
    let ops = OPS.lock().unwrap_or_else(|e| e.into_inner());
    ops.get(op).map(|(_, report)| TaskOp { op: op.to_owned(), report: report.clone() })
}

/// Records `op` as running. False: it is known already.
fn claim(op: &str) -> bool {
    let mut ops = OPS.lock().unwrap_or_else(|e| e.into_inner());
    ops.retain(|_, (at, report)| report.is_none() || at.elapsed() < KEEP);
    if ops.contains_key(op) {
        return false;
    }
    if ops.len() >= MAX_OPS {
        // The oldest finished one goes first.
        if let Some(old) = ops.iter().filter(|(_, v)| v.1.is_some()).min_by_key(|(_, v)| v.0).map(|(k, _)| k.clone()) {
            ops.remove(&old);
        }
    }
    ops.insert(op.to_owned(), (Instant::now(), None));
    true
}

fn finish(op: &str, report: TaskReport) {
    let mut ops = OPS.lock().unwrap_or_else(|e| e.into_inner());
    ops.insert(op.to_owned(), (Instant::now(), Some(report)));
}

fn check_op(op: &str) -> Result<(), Error> {
    if op.is_empty() || op.len() > 64 || !op.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(Error::Invalid { message: "the operation id is not valid".into() });
    }
    Ok(())
}

pub(super) async fn answer(request: Request) -> Result<Response, Error> {
    let (op, work): (String, Box<dyn FnOnce() -> TaskReport + Send>) = match request {
        Request::TaskStatus { op } => {
            return state(&op)
                .map(|op| Response::TaskOp { op })
                .ok_or_else(|| Error::NotFound { message: "this Host does not know that send".into() });
        }
        Request::TaskSend { op, to, task, replace, confirmed } => {
            let to = match to {
                TaskTo::Session { session } => To::Session(session),
                TaskTo::Skipper { scope } => To::Skipper(scope),
                TaskTo::Task { uid } => To::Task(uid),
            };
            (op, Box::new(move || send::send(&super::schedules::cli(), &skiff_core::state::socket(), &to, &task, replace, &confirmed)))
        }
        Request::TaskStart { op, worktree, task_type, task } => {
            // Checked before the operation starts: a folder the Host does
            // not know is a plain refusal.
            let dir = tokio::task::spawn_blocking(move || known_worktree(&worktree, Reach::Files))
                .await
                .unwrap_or_else(|e| Err(super::failed(e)))?;
            (op, Box::new(move || send::start(&super::schedules::cli(), &skiff_core::state::socket(), Path::new(&dir), &task_type, task.as_deref())))
        }
        _ => unreachable!("the caller routes only task_send requests here"),
    };
    check_op(&op)?;
    if claim(&op) {
        let id = op.clone();
        std::thread::spawn(move || finish(&id, work()));
    }
    let now = state(&op).unwrap_or(TaskOp { op, report: None });
    Ok(Response::TaskOp { op: now })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repeat of a known operation starts nothing and answers its state.
    #[test]
    fn an_operation_runs_once() {
        assert!(claim("op-once-1"));
        assert!(!claim("op-once-1"));
        assert_eq!(state("op-once-1").unwrap().report, None);
        finish("op-once-1", TaskReport { session: Some("s1".into()), ..Default::default() });
        assert!(!claim("op-once-1"));
        assert_eq!(state("op-once-1").unwrap().report.unwrap().session.as_deref(), Some("s1"));
        assert!(check_op("bad op").is_err());
    }
}

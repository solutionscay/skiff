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

/// This service offers `task_send@1`. Off until the apps' Send task and
/// New session dialogs ship: the contract can still change.
pub(super) const OFFERED: bool = false;

/// How long a finished operation stays readable.
const KEEP: Duration = Duration::from_secs(30 * 60);
/// At most this many finished operations are kept.
const MAX_OPS: usize = 256;
/// At most this many operations run at once. Each holds a CLI process and
/// a thread until it ends; past this a new one is `host_busy`.
const MAX_ACTIVE: usize = 8;

/// Each operation by id: when it started, and its report once it ended.
static OPS: LazyLock<Mutex<HashMap<String, (Instant, Option<TaskReport>)>>> = LazyLock::new(Mutex::default);

fn ops() -> std::sync::MutexGuard<'static, HashMap<String, (Instant, Option<TaskReport>)>> {
    OPS.lock().unwrap_or_else(|e| e.into_inner())
}

fn state(op: &str) -> Option<TaskOp> {
    ops().get(op).map(|(_, report)| TaskOp { op: op.to_owned(), report: report.clone() })
}

/// A running operation's place: it ends with a report, also when its work
/// panics or its thread never starts.
struct Permit(String);

impl Drop for Permit {
    fn drop(&mut self) {
        let mut ops = ops();
        if let Some(entry) = ops.get_mut(&self.0) {
            if entry.1.is_none() {
                *entry = (Instant::now(), Some(TaskReport { error: Some("the send stopped on the Host before it ended".into()), ..Default::default() }));
            }
        }
    }
}

/// What `claim` found.
enum Claim {
    New(Permit),
    Known,
}

/// Records `op` as running. A known op starts nothing. A full Host is busy.
fn claim(op: &str) -> Result<Claim, Error> {
    let mut ops = ops();
    ops.retain(|_, (at, report)| report.is_none() || at.elapsed() < KEEP);
    if ops.contains_key(op) {
        return Ok(Claim::Known);
    }
    if ops.values().filter(|v| v.1.is_none()).count() >= MAX_ACTIVE {
        return Err(Error::HostBusy);
    }
    while ops.len() >= MAX_OPS {
        // The oldest finished one goes first. There is one: at most MAX_ACTIVE run.
        let Some(old) = ops.iter().filter(|(_, v)| v.1.is_some()).min_by_key(|(_, v)| v.0).map(|(k, _)| k.clone()) else { break };
        ops.remove(&old);
    }
    ops.insert(op.to_owned(), (Instant::now(), None));
    Ok(Claim::New(Permit(op.to_owned())))
}

fn finish(permit: Permit, report: TaskReport) {
    ops().insert(permit.0.clone(), (Instant::now(), Some(report)));
    drop(permit);
}

fn check_op(op: &str) -> Result<(), Error> {
    if op.is_empty() || op.len() > 64 || !op.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(Error::Invalid { message: "the operation id is not valid".into() });
    }
    Ok(())
}

fn error_line(e: Error) -> String {
    match e {
        Error::NotFound { message } | Error::Invalid { message } | Error::OperationFailed { message } | Error::Permission { message } | Error::Conflict { message } => message,
        other => other.to_string(),
    }
}

fn refused(line: String) -> TaskReport {
    TaskReport { error: Some(line), ..Default::default() }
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
                TaskTo::Session { session, generation } => To::Session { id: session, generation },
                TaskTo::Skipper { scope } => To::Skipper(scope),
                TaskTo::Task { uid, pane, generation } => To::Task { uid, pane, generation },
            };
            (op, Box::new(move || send::send(&super::schedules::cli(), &skiff_core::state::socket(), &to, &task, replace, &confirmed)))
        }
        // The worktree check runs in the operation: it is registered first,
        // and a refusal is its result.
        Request::TaskStart { op, worktree, task_type, task } => (
            op,
            Box::new(move || match known_worktree(&worktree, Reach::Files) {
                Ok(dir) => send::start(&super::schedules::cli(), &skiff_core::state::socket(), Path::new(&dir), &task_type, task.as_deref()),
                Err(e) => refused(error_line(e)),
            }),
        ),
        _ => unreachable!("the caller routes only task_send requests here"),
    };
    check_op(&op)?;
    if let Claim::New(permit) = claim(&op)? {
        let spawned = std::thread::Builder::new().name("task-send".into()).spawn(move || finish(permit, work()));
        // No thread: the permit went with the closure, and its drop recorded the end.
        if let Err(e) = spawned {
            eprintln!("skiff-host: cannot start a send: {e}");
        }
    }
    let now = state(&op).unwrap_or(TaskOp { op, report: None });
    Ok(Response::TaskOp { op: now })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests share the Host's one operation table and its eight slots:
    /// one at a time.
    static TABLE: Mutex<()> = Mutex::new(());

    /// While `task_send` is off, the Hello does not offer it, so a request
    /// of its family is refused as unsupported.
    #[test]
    fn task_send_is_not_offered_while_off() {
        let offered = super::super::capabilities().iter().any(|c| c.name == skiff_host_api::TASK_SEND);
        assert_eq!(offered, OFFERED);
    }

    /// A repeat of a known operation starts nothing and answers its state.
    #[test]
    fn an_operation_runs_once() {
        let _one = TABLE.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(Claim::New(p)) = claim("op-once-1") else { panic!("new") };
        assert!(matches!(claim("op-once-1"), Ok(Claim::Known)));
        assert_eq!(state("op-once-1").unwrap().report, None);
        finish(p, TaskReport { session: Some("s1".into()), ..Default::default() });
        assert!(matches!(claim("op-once-1"), Ok(Claim::Known)));
        assert_eq!(state("op-once-1").unwrap().report.unwrap().session.as_deref(), Some("s1"));
        assert!(check_op("bad op").is_err());
    }

    /// A Host with its sends all running answers busy, and an operation
    /// whose work never ran still ends with a report.
    #[test]
    fn running_sends_are_bounded_and_always_end() {
        let _one = TABLE.lock().unwrap_or_else(|e| e.into_inner());
        let permits: Vec<Permit> = (0..MAX_ACTIVE)
            .filter_map(|i| match claim(&format!("op-busy-{i}")) {
                Ok(Claim::New(p)) => Some(p),
                _ => None,
            })
            .collect();
        assert!(matches!(claim("op-busy-more"), Err(Error::HostBusy)));
        drop(permits);
        assert!(state("op-busy-0").unwrap().report.unwrap().error.is_some());
        assert!(matches!(claim("op-busy-more"), Ok(Claim::New(_))));
    }
}

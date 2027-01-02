//! `task_send@1`: Send task… and New session… of a client, done by this
//! Host's own `skiff` CLI, as the person at a shell does it.
use std::path::Path;

use skiff_client::send::{self, Refusal, To};
use skiff_host_api::{Error, Request, Response, TaskTo};

use super::{blocking, failed, known_worktree, Reach};

pub(super) async fn answer(request: Request) -> Result<Response, Error> {
    match request {
        Request::TaskSend { to, task, replace } => {
            let to = match to {
                TaskTo::Session { session } => To::Session(session),
                TaskTo::Skipper { scope } => To::Skipper(scope),
            };
            blocking(move || {
                send::send(&super::schedules::cli(), &skiff_core::state::socket(), &to, &task, replace).map_err(typed)?;
                Ok(Response::Ok)
            })
            .await
        }
        Request::TaskStart { worktree, task_type, task } => {
            let id = tokio::task::spawn_blocking(move || {
                let dir = known_worktree(&worktree, Reach::Files)?;
                send::start(&super::schedules::cli(), &skiff_core::state::socket(), Path::new(&dir), &task_type, task.as_deref()).map_err(typed)
            })
            .await
            .unwrap_or_else(|e| Err(failed(e)))?;
            let s = super::live_sessions().await?.into_iter().find(|s| s.id == id);
            let s = s.ok_or_else(|| Error::OperationFailed { message: format!("session {id} is gone") })?;
            Ok(Response::Session { session: Box::new(skiff_client::host::project_session(s)?) })
        }
        _ => unreachable!("the caller routes only task_send requests here"),
    }
}

/// A held session is `conflict`, so the client can offer to replace its task.
fn typed(r: Refusal) -> Error {
    match r {
        Refusal::Held(message) => Error::Conflict { message },
        Refusal::Refused(message) => Error::Invalid { message },
    }
}

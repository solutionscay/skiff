//! The event log of a daemon that names `events@1`.

use anyhow::{bail, Result};
use skiff_core::{
    events::{After, LogEvent, LogMessage, LogStatus, FEATURE},
    protocol::{Request, Response},
};
use tokio::sync::mpsc;

use crate::Client;

/// What an older skiffd makes of a request of the event log.
pub const NO_LOG: &str = "this skiffd keeps no event log. Run skiff daemon reload.";

/// The reply to an open.
#[derive(Debug, Clone, PartialEq)]
pub struct LogOpened {
    pub log: String,
    pub head: u64,
    pub oldest: u64,
    /// The pages start after this number.
    pub cursor: u64,
    /// `ok`, or `reset`: read the current state again, then follow.
    pub state: String,
}

/// One page of the log.
#[derive(Debug, Clone, PartialEq)]
pub struct LogPage {
    pub log: String,
    pub head: u64,
    pub oldest: u64,
    /// The time of the oldest event kept, Unix ms. 0: no event.
    pub oldest_at: u64,
    pub events: Vec<LogEvent>,
}

fn refused(message: String) -> anyhow::Error {
    // A daemon that predates the log does not know the command.
    if message.starts_with("bad request") {
        anyhow::anyhow!(NO_LOG)
    } else {
        anyhow::anyhow!(message)
    }
}

impl Client {
    /// The daemon keeps an event log.
    pub async fn has_events(&self) -> Result<bool> {
        Ok(self.daemon_info().await?.features.iter().any(|f| f == FEATURE))
    }

    /// Follows the log on this connection: the reply, and the pages and the
    /// end of the subscription as they come. One follower for each client:
    /// a second open takes the pages from the first.
    pub async fn events_open(&self, sub: Option<&str>, after: Option<After>) -> Result<(LogOpened, mpsc::UnboundedReceiver<LogMessage>)> {
        let (tx, rx) = mpsc::unbounded_channel();
        // Before the request: no page comes before its reader is there.
        *self.logs.lock().unwrap() = Some(tx);
        match self.request(Request::EventsOpen { sub: sub.map(str::to_string), after }).await? {
            Response::EventsOpened { log, head, oldest, cursor, state } => Ok((LogOpened { log, head, oldest, cursor, state }, rx)),
            Response::Error { message } => Err(refused(message)),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// Every event up to `seq` is processed.
    pub async fn events_ack(&self, sub: &str, seq: u64) -> Result<()> {
        match self.request(Request::EventsAck { sub: sub.to_string(), seq }).await? {
            Response::Ok => Ok(()),
            Response::Error { message } => Err(refused(message)),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// One page after `after`, of `tasks` only when it names any.
    pub async fn events_read(&self, after: u64, limit: Option<u32>, tasks: Vec<String>) -> Result<LogPage> {
        match self.request(Request::EventsRead { after, limit, task: tasks }).await? {
            Response::EventsPage { log, head, oldest, oldest_at, events } => Ok(LogPage { log, head, oldest, oldest_at, events }),
            Response::Error { message } => Err(refused(message)),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// The log's state. `None` from a daemon that predates the log. One
    /// that leaves a newer file alone names no `events@1` and still answers.
    pub async fn events_status(&self) -> Result<Option<LogStatus>> {
        match self.request(Request::EventsStatus).await? {
            Response::EventsStatus { status } => Ok(Some(status)),
            Response::Error { message } if message.starts_with("bad request") => Ok(None),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }
}

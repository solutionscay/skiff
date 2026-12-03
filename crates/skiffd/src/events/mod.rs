//! The event log (#317): `events.db`, one writer thread, and the
//! subscriptions that follow it.
//!
//! [`record`] puts an event on a bounded queue and never waits: it is safe
//! under a session's lock and on a PTY reader. The events thread takes the
//! queue, gives each event its number at commit, and only then tells the
//! subscribers. No session lock, PTY reader or executor thread waits for
//! SQLite. A consumer follows from a cursor; what it missed, it reads from
//! the file. A gap is written as an event (`log.gap`), never hidden.

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, OnceLock,
    },
    time::Duration,
};

use skiff_core::events::{After, LogEvent, LogStatus, DEGRADED};
use tokio::sync::{oneshot, watch};

mod db;
mod ingest;
mod subs;
mod writer;

#[cfg(test)]
mod tests;

pub use subs::follow;

/// The most records that wait for the events thread. One more is dropped
/// and counted, and the log says so with a `log.gap`.
const QUEUE: usize = 65_536;
/// How long a request waits for the events thread.
const ASK_WAIT: Duration = Duration::from_secs(5);
/// How long `events_status` waits for the write that tests the log.
pub const PROBE_WAIT: Duration = Duration::from_secs(2);

/// One event as the daemon's code hands it over: values only.
#[derive(Debug, Clone)]
pub struct Record {
    pub at: u64,
    pub kind: &'static str,
    pub session: Option<String>,
    pub gen: Option<u64>,
    pub data: serde_json::Value,
}

/// What a connection asks of the events thread.
pub(crate) enum Ask {
    Open { conn: u64, sub: Option<String>, after: Option<After>, reply: oneshot::Sender<Result<Opened, String>> },
    Ack { conn: u64, sub: String, seq: u64, reply: oneshot::Sender<Result<(), String>> },
    Read { after: u64, limit: usize, tasks: Vec<String>, holder: Option<(String, u64, u64)>, reply: oneshot::Sender<Result<Page, String>> },
    Status { reply: oneshot::Sender<LogStatus> },
    /// The connection ended: its names are free.
    Gone { conn: u64 },
    /// Commit, close the file and answer.
    Close { reply: mpsc::Sender<()> },
}

pub(crate) enum Msg {
    Record(Record),
    Ask(Ask),
}

/// The reply to an open.
#[derive(Debug, Clone)]
pub struct Opened {
    pub log: String,
    pub head: u64,
    pub oldest: u64,
    pub cursor: u64,
    pub state: &'static str,
    /// Which open of the name this is: a later one takes the name over.
    pub epoch: u64,
}

#[derive(Debug, Clone)]
pub struct Page {
    pub log: String,
    pub head: u64,
    pub oldest: u64,
    pub oldest_at: u64,
    pub events: Vec<LogEvent>,
}

struct Handle {
    tx: mpsc::SyncSender<Msg>,
    /// Records the queue had no room for, not yet written as a gap.
    dropped: AtomicU64,
    /// The head after each commit, and a count that moves when a name
    /// changes hands: both wake the followers.
    news: watch::Sender<(u64, u64)>,
    /// The file is of a newer skiffd: this one serves no `events@1`.
    off: AtomicBool,
}

static LOG: OnceLock<Handle> = OnceLock::new();

/// Where the log is: beside the workspace file this daemon saves.
pub fn path() -> PathBuf {
    skiff_core::state::events_beside(&crate::paths::state())
}

/// Starts the events thread. `adopted`: this image took the sessions over
/// in a reload. With no call, [`record`] does nothing and the requests
/// answer that there is no log: as in a unit test of the pool.
pub fn spawn(adopted: bool) {
    let (tx, rx) = mpsc::sync_channel(QUEUE);
    let (news, _) = watch::channel((0, 0));
    if LOG.set(Handle { tx, dropped: AtomicU64::new(0), news, off: AtomicBool::new(false) }).is_err() {
        return;
    }
    let (started, start) = mpsc::sync_channel(1);
    let _ = std::thread::Builder::new().name("events".into()).spawn(move || writer::run(path(), rx, adopted, started));
    // The first `Pong` says whether this daemon serves the log. A file that
    // does not answer leaves the log on: it is degraded, and says so.
    if start.recv_timeout(Duration::from_secs(2)) == Ok(writer::Start::Off) {
        if let Some(log) = LOG.get() {
            log.off.store(true, Ordering::Relaxed);
        }
    }
}

/// This daemon serves `events@1`.
pub fn serves() -> bool {
    LOG.get().is_some_and(|l| !l.off.load(Ordering::Relaxed))
}

/// Hands one event to the log. Never waits and takes no lock of the pool.
pub fn record(record: Record) {
    let Some(log) = LOG.get() else { return };
    if log.tx.try_send(Msg::Record(record)).is_err() {
        log.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn take_dropped() -> u64 {
    LOG.get().map_or(0, |l| l.dropped.swap(0, Ordering::Relaxed))
}

pub(crate) fn publish(head: u64, epoch: u64) {
    if let Some(log) = LOG.get() {
        log.news.send_replace((head, epoch));
    }
}

/// Wakes when the head moves or a name changes hands.
pub(crate) fn news() -> Option<watch::Receiver<(u64, u64)>> {
    LOG.get().map(|l| l.news.subscribe())
}

fn ask(a: Ask) -> Result<(), String> {
    let log = LOG.get().ok_or("this skiffd keeps no event log")?;
    log.tx.try_send(Msg::Ask(a)).map_err(|_| "the event log is busy".to_string())
}

async fn answer<T>(rx: oneshot::Receiver<T>, wait: Duration) -> Result<T, String> {
    match tokio::time::timeout(wait, rx).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(_)) => Err("the event log closed".into()),
        Err(_) => Err(format!("the event log did not answer in {} s", wait.as_secs())),
    }
}

pub async fn open(conn: u64, sub: Option<String>, after: Option<After>) -> Result<Opened, String> {
    let (reply, rx) = oneshot::channel();
    ask(Ask::Open { conn, sub, after, reply })?;
    answer(rx, ASK_WAIT).await?
}

pub async fn ack(conn: u64, sub: String, seq: u64) -> Result<(), String> {
    let (reply, rx) = oneshot::channel();
    ask(Ask::Ack { conn, sub, seq, reply })?;
    answer(rx, ASK_WAIT).await?
}

/// One page after `after`. `holder`: the name, connection and epoch of the
/// subscription that reads; the page is refused once another holds the name.
pub async fn read(after: u64, limit: usize, tasks: Vec<String>, holder: Option<(String, u64, u64)>) -> Result<Page, String> {
    let (reply, rx) = oneshot::channel();
    ask(Ask::Read { after, limit, tasks, holder, reply })?;
    answer(rx, ASK_WAIT).await?
}

/// The log's state after a write that tests it. The deadline is this
/// caller's own timer, so a writer that is stuck is said, not waited for.
pub async fn status() -> LogStatus {
    let off = |why: &str| LogStatus { state: DEGRADED.into(), why: Some(why.to_string()), ..Default::default() };
    let (reply, rx) = oneshot::channel();
    if let Err(e) = ask(Ask::Status { reply }) {
        return off(&e);
    }
    match tokio::time::timeout(PROBE_WAIT, rx).await {
        Ok(Ok(s)) => s,
        Ok(Err(_)) => off("the event log closed"),
        Err(_) => off(&format!("the writer did not answer in {} s", PROBE_WAIT.as_secs())),
    }
}

/// The connection `conn` ended.
pub fn gone(conn: u64) {
    let _ = ask(Ask::Gone { conn });
}

/// Commits what waits and closes the file, waiting at most `wait`. A reload
/// calls it at its hand-over step, a stop before it exits.
pub fn close(wait: Duration) {
    let (reply, rx) = mpsc::channel();
    if ask(Ask::Close { reply }).is_ok() {
        let _ = rx.recv_timeout(wait);
    }
}

//! The session state log (#306): `session-log.db` beside the workspace file.
//! One row for each change of a session's state, waiting cause or blocked
//! kind, held 2 s so a flap writes nothing, plus start, exit and `shell`
//! rows. skiffd writes it on its own thread, a subscriber to the pool's
//! events: never on the session lock or a PTY reader. skiff-host reads it
//! read-only for `session_log@1`.
//!
//! A reload writes what it holds and closes the file; the new image opens it
//! again and writes no start row for a session it adopts. A start after a
//! stop ends each session that did not come back with an exit row, cause
//! `lost`, at the time of the newest row.

mod coalesce;
mod db;
mod rows;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, OnceLock},
    time::Duration,
};

use anyhow::Result;
use skiff_core::{
    protocol::Event,
    session::{now_ms, SessionInfo, SessionState},
};
use tokio::sync::{broadcast::{self, error::{RecvError, TryRecvError}}, mpsc as channel};

use crate::session::SessionPool;
use coalesce::Track;
use db::{Db, Op};
use rows::{observe, session_row, Key, Row, CAUSE_EXIT, CAUSE_KILL, CAUSE_LOST, EXIT};

/// Rows wait at most this long for their transaction.
const COMMIT_MS: u64 = 1000;
/// A transaction starts at once when this many writes wait.
const COMMIT_ROWS: usize = 50;
/// Writes kept while the file cannot be written. Older ones go.
const KEEP_OPS: usize = 10_000;
/// A failed write is logged at most this often.
const WARN_EVERY_MS: u64 = 60_000;
/// The prune runs at start and this often.
const PRUNE_EVERY_MS: u64 = 6 * 60 * 60 * 1000;
/// The retention setting is read again this often.
const SETTING_EVERY_MS: u64 = 60_000;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// After a close the file stays closed this long, and events wait in the
/// channel: a reload execs in that time, and one that fails loses nothing.
const CLOSED_MS: u64 = 5000;

/// The log of this daemon: beside the workspace file it saves.
pub fn path() -> PathBuf {
    skiff_core::state::session_log_beside(&crate::paths::state())
}

/// One session the log follows.
struct Followed {
    started_at: u64,
    track: Track,
    /// The wrapper handed the agent over to the shell: `agent_exit` came
    /// while the log followed the session. A restore keeps an old
    /// `agent_exit`, which is no hand-over. Ends when an agent is in front.
    handed_off: bool,
    /// `agent_exit` at the last look; `None` before the first.
    agent_exit: Option<bool>,
    name: Option<String>,
    agent: Option<String>,
    actor: Option<String>,
}

/// The writer's state: the open file, each running session's track, and
/// the writes that wait for their transaction.
pub(crate) struct Writer {
    db: Db,
    followed: HashMap<String, Followed>,
    ops: Vec<Op>,
    first_op_at: Option<u64>,
    warned_at: u64,
}

impl Writer {
    /// Opens the log and squares it with the sessions that run now: a
    /// session the log has open and that runs is adopted with no start row;
    /// one that does not run ends `lost` at the newest row's time; one the
    /// log does not have gets its start row.
    pub fn open(path: &Path, live: &[SessionInfo], now: u64) -> Result<Self> {
        let db = Db::open(path)?;
        let mut w = Self { db, followed: HashMap::new(), ops: Vec::new(), first_op_at: None, warned_at: 0 };
        let newest = w.db.newest()?;
        let running: HashMap<(&str, u64), &SessionInfo> =
            live.iter().filter(|i| !i.peek).map(|i| ((i.id.as_str(), i.started_at), i)).collect();
        for open in w.db.open_sessions()? {
            match running.get(&(open.id.as_str(), open.started_at)) {
                Some(info) if info.state != SessionState::Done => {
                    w.followed.insert(
                        open.id.clone(),
                        Followed {
                            started_at: open.started_at,
                            handed_off: open.last.state == rows::SHELL,
                            agent_exit: Some(info.agent_exit.is_some()),
                            track: Track::new(open.last),
                            name: open.name,
                            agent: open.agent,
                            actor: open.actor,
                        },
                    );
                }
                Some(info) => w.end(&open.id, open.started_at, newest.max(open.started_at), CAUSE_EXIT, info.exit_code, now),
                None => w.end(&open.id, open.started_at, newest.max(open.started_at), CAUSE_LOST, None, now),
            }
        }
        for info in live.iter().filter(|i| !i.peek && i.state != SessionState::Done) {
            if !w.followed.contains_key(&info.id) && !w.db.has_session(&info.id, info.started_at)? {
                w.created(info, now);
            }
            w.changed(info, now);
        }
        w.commit(now);
        Ok(w)
    }

    fn push(&mut self, op: Op, now: u64) {
        self.first_op_at.get_or_insert(now);
        self.ops.push(op);
    }

    /// Writes an exit row for a session the log has open, and ends it.
    fn end(&mut self, id: &str, started_at: u64, at: u64, cause: &str, code: Option<i32>, now: u64) {
        let key = Key { state: EXIT, cause: Some(cause.into()), kind: None };
        self.push(Op::Row(Row { session: id.into(), at, key, msg: None, code }), now);
        self.push(Op::Ended { id: id.into(), started_at, at }, now);
    }

    /// A new session: its `sessions` row and its start row.
    pub fn created(&mut self, info: &SessionInfo, now: u64) {
        if info.peek || self.followed.contains_key(&info.id) {
            return;
        }
        let row = session_row(info);
        let started_at = if info.started_at == 0 { now } else { info.started_at };
        let followed = Followed {
            started_at,
            track: Track::new(Key::start()),
            handed_off: false,
            agent_exit: None,
            name: row.name.clone(),
            agent: row.agent.clone(),
            actor: row.actor.clone(),
        };
        self.followed.insert(info.id.clone(), followed);
        self.push(Op::Session(rows::SessionRow { started_at, ..row }), now);
        self.push(Op::Row(Row { session: info.id.clone(), at: started_at, key: Key::start(), msg: None, code: None }), now);
        self.changed(info, now);
    }

    /// The session's info now: a change of state, cause or kind goes to the
    /// hold; a new name, agent or Skipper scope updates its `sessions` row.
    pub fn changed(&mut self, info: &SessionInfo, now: u64) {
        let Some(f) = self.followed.get_mut(&info.id) else { return };
        let (id, started_at) = (info.id.clone(), f.started_at);
        let mut ops = Vec::new();
        let name = rows::name(info);
        if name != f.name {
            f.name = name.clone();
            ops.push(Op::Name { id: id.clone(), started_at, name });
        }
        // A session that ran a shell first takes the agent it runs later.
        if let Some(agent) = info.was.as_ref().map(|w| w.agent.clone()) {
            if f.agent.as_deref() != Some(agent.as_str()) {
                f.agent = Some(agent.clone());
                ops.push(Op::Agent { id: id.clone(), started_at, agent: Some(agent) });
            }
        }
        // A retired Skipper keeps its lane: only a new scope changes it.
        let actor = rows::actor(info);
        if actor.is_some() && actor != f.actor {
            f.actor = actor.clone();
            ops.push(Op::Actor { id: id.clone(), started_at, actor });
        }
        let exit = info.agent_exit.is_some();
        if f.agent_exit == Some(false) && exit {
            f.handed_off = true;
        }
        f.agent_exit = Some(exit);
        // An agent in front takes `agent_exit` away: it runs again. Until
        // then the program in front may still read as the agent that left.
        if rows::agent_in_front(info) && !exit {
            f.handed_off = false;
        }
        if let Some((key, msg, code)) = observe(info, f.handed_off) {
            f.track.observe(Row { session: id, at: now, key, msg, code }, now);
        }
        for op in ops {
            self.push(op, now);
        }
    }

    /// The process ended: the held change, then the exit row.
    pub fn exited(&mut self, id: &str, code: Option<i32>, now: u64) {
        self.finish(id, CAUSE_EXIT, code, now);
    }

    /// The session was removed. One that still ran ends with cause `kill`.
    pub fn removed(&mut self, id: &str, now: u64) {
        self.finish(id, CAUSE_KILL, None, now);
    }

    fn finish(&mut self, id: &str, cause: &str, code: Option<i32>, now: u64) {
        let Some(mut f) = self.followed.remove(id) else { return };
        if let Some(row) = f.track.take() {
            self.push(Op::Row(row), now);
        }
        self.end(id, f.started_at, now, cause, code, now);
    }

    /// After missed events: each session that runs is compared with its
    /// last row, a new one gets its start row, and one that is gone ends.
    pub fn resync(&mut self, live: &[SessionInfo], now: u64) {
        let ids: Vec<String> = self.followed.keys().cloned().collect();
        for id in ids {
            match live.iter().find(|i| i.id == id) {
                Some(info) if info.started_at != self.followed[&id].started_at => {
                    self.removed(&id, now);
                }
                Some(info) if info.state == SessionState::Done => self.exited(&id, info.exit_code, now),
                Some(_) => {}
                None => self.removed(&id, now),
            }
        }
        for info in live.iter().filter(|i| i.state != SessionState::Done) {
            self.created(info, now);
            self.changed(info, now);
        }
    }

    /// Writes each change that has waited out its hold, and commits when
    /// a second has passed or enough writes wait.
    pub fn tick(&mut self, now: u64) {
        let due: Vec<Row> = self.followed.values_mut().filter_map(|f| f.track.due(now)).collect();
        for row in due {
            self.push(Op::Row(row), now);
        }
        let waited = self.first_op_at.is_some_and(|t| now.saturating_sub(t) >= COMMIT_MS);
        if waited || self.ops.len() >= COMMIT_ROWS {
            self.commit(now);
        }
    }

    /// Writes every held change and commits: before a reload or a stop.
    pub fn flush(&mut self, now: u64) {
        let held: Vec<Row> = self.followed.values_mut().filter_map(|f| f.track.take()).collect();
        for row in held {
            self.push(Op::Row(row), now);
        }
        self.commit(now);
    }

    fn commit(&mut self, now: u64) {
        if self.ops.is_empty() {
            return;
        }
        match self.db.write(&self.ops) {
            Ok(()) => {
                self.ops.clear();
                self.first_op_at = None;
            }
            Err(e) => {
                if now.saturating_sub(self.warned_at) >= WARN_EVERY_MS {
                    self.warned_at = now;
                    tracing::warn!("session log: write failed: {e:#}");
                }
                if self.ops.len() > KEEP_OPS {
                    let extra = self.ops.len() - KEEP_OPS;
                    self.ops.drain(..extra);
                }
                // Try again in a second.
                self.first_op_at = Some(now);
            }
        }
    }

    /// Drops rows older than `days` days. `0` keeps all.
    pub fn prune(&mut self, days: u32, now: u64) {
        self.commit(now);
        if days == 0 {
            return;
        }
        match self.db.prune(now.saturating_sub(u64::from(days) * DAY_MS)) {
            Ok(0) => {}
            Ok(n) => tracing::info!("session log: pruned {n} rows older than {days} days"),
            Err(e) => tracing::warn!("session log: prune failed: {e:#}"),
        }
    }
}

/// What the pool asks of the writer thread.
enum Ask {
    /// Write what it holds, close the file and answer. It opens again after
    /// [`CLOSED_MS`]: a reload that fails carries on.
    Close(mpsc::Sender<()>),
}

static ASK: OnceLock<channel::UnboundedSender<Ask>> = OnceLock::new();

/// Starts the writer thread on the pool's events.
pub fn spawn(pool: Arc<SessionPool>) {
    let events = pool.subscribe();
    let (tx, rx) = channel::unbounded_channel();
    if ASK.set(tx).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("session-log".into()).spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("session log timer");
        runtime.block_on(run(pool, events, rx));
    });
}

/// Writes what the writer holds and closes the file, waiting at most `wait`.
/// A reload calls it at its hand-over step, a stop before it exits.
pub fn close(wait: Duration) {
    let Some(ask) = ASK.get() else { return };
    let (tx, rx) = mpsc::channel();
    if ask.send(Ask::Close(tx)).is_ok() {
        let _ = rx.recv_timeout(wait);
    }
}

fn log_days() -> u32 {
    skiff_core::config::load().map(|c| c.sessions.log_days()).unwrap_or(skiff_core::config::LOG_DAYS)
}

async fn run(pool: Arc<SessionPool>, mut events: broadcast::Receiver<Event>, mut asks: channel::UnboundedReceiver<Ask>) {
    let path = path();
    let mut writer: Option<Writer> = None;
    let mut received = None;
    let mut failed_at = 0;
    let mut days = log_days();
    let (mut pruned_at, mut read_at, mut closed_until) = (0, now_ms(), 0);
    loop {
        let now = now_ms();
        if now < closed_until {
            tokio::select! {
                ask = asks.recv() => match ask {
                    Some(Ask::Close(done)) => { let _ = done.send(()); }
                    None => return,
                },
                _ = tokio::time::sleep(Duration::from_millis(closed_until - now)) => {}
            }
            continue;
        }
        if writer.is_none() && now.saturating_sub(failed_at) >= WARN_EVERY_MS {
            match Writer::open(&path, &pool.list(), now) {
                Ok(w) => writer = Some(w),
                Err(e) => {
                    failed_at = now;
                    tracing::warn!("session log: cannot open {}: {e:#}", path.display());
                }
            }
        }
        loop {
            match received.take().unwrap_or_else(|| events.try_recv()) {
                Ok(event) => {
                    if let Some(w) = writer.as_mut() {
                        handle(w, &pool, event, now_ms());
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Lagged(n)) => {
                    tracing::warn!("session log: missed {n} events; reading the session list");
                    if let Some(w) = writer.as_mut() {
                        w.resync(&pool.list(), now_ms());
                    }
                }
                Err(TryRecvError::Closed) => {
                    if let Some(w) = writer.as_mut() {
                        w.flush(now_ms());
                    }
                    return;
                }
            }
        }
        let now = now_ms();
        if now.saturating_sub(read_at) >= SETTING_EVERY_MS {
            read_at = now;
            let read = log_days();
            if read != days {
                days = read;
                pruned_at = 0;
            }
        }
        if let Some(w) = writer.as_mut() {
            w.tick(now);
            if pruned_at == 0 || now.saturating_sub(pruned_at) >= PRUNE_EVERY_MS {
                pruned_at = now;
                w.prune(days, now);
            }
        }
        let mut deadline = read_at + SETTING_EVERY_MS;
        if let Some(w) = &writer {
            deadline = deadline.min(pruned_at + PRUNE_EVERY_MS);
            if let Some(at) = w.first_op_at {
                deadline = deadline.min(at + COMMIT_MS);
            }
            if let Some(at) = w.followed.values().filter_map(|f| f.track.deadline()).min() {
                deadline = deadline.min(at);
            }
        } else {
            deadline = deadline.min(failed_at + WARN_EVERY_MS);
        }
        tokio::select! {
            biased;
            ask = asks.recv() => {
                let Some(Ask::Close(done)) = ask else { return };
                if let Some(mut w) = writer.take() {
                    w.flush(now_ms());
                }
                closed_until = now_ms() + CLOSED_MS;
                failed_at = 0;
                let _ = done.send(());
            }
            _ = tokio::time::sleep(Duration::from_millis(deadline.saturating_sub(now_ms()))) => {}
            event = events.recv() => {
                received = Some(event.map_err(|err| match err {
                    RecvError::Closed => TryRecvError::Closed,
                    RecvError::Lagged(n) => TryRecvError::Lagged(n),
                }));
            }
        }
    }
}

fn handle(w: &mut Writer, pool: &SessionPool, event: Event, now: u64) {
    match event {
        Event::SessionCreated { session } => w.created(&session, now),
        Event::SessionUpdated { session } => w.changed(&session, now),
        Event::State { session, state } if state != SessionState::Done => {
            if let Some(s) = pool.get(&session) {
                w.changed(&s.info(), now);
            }
        }
        Event::Exit { session, code, .. } => w.exited(&session, code, now),
        Event::SessionRemoved { session } => w.removed(&session, now),
        _ => {}
    }
}

#[cfg(test)]
mod tests;

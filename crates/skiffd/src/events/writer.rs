//! The events thread: the only code that touches `events.db`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender},
    time::{Duration, Instant},
};

use serde_json::json;
use skiff_core::{
    events::{After, Failure, LogStatus, SubStatus, DAEMON_RELOADED, DAEMON_STARTED, DEGRADED, GAP_DISK, GAP_LEDGER, GAP_OVERFLOW, GAP_UNCLEAN, LOG_GAP, OFF, OK, READ_MAX, RESET},
    session::now_ms,
};

use super::{
    db::{Db, OpenError, Row},
    ingest::{Ingest, SOURCE},
    publish, take_dropped, Ask, Msg, Opened, Page, Record,
};

/// At most one commit in this time under load.
const COMMIT_EVERY: Duration = Duration::from_millis(20);
/// The wait with nothing to commit.
const IDLE: Duration = Duration::from_millis(200);
/// The most events in one commit.
const BATCH: usize = 4096;
/// How often a log that does not write is tried again.
const RETRY: Duration = Duration::from_secs(10);
const PRUNE_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const FAILURE: &str = "failure";

/// What the start found, for [`super::spawn`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Start {
    Ok,
    Degraded,
    Off,
}

struct Writer {
    path: PathBuf,
    db: Option<Db>,
    /// Why there is no `db`. With `off` set it is never tried again.
    why: Option<String>,
    off: bool,
    retry_at: Instant,
    /// The first event of this image is not written yet.
    first: Option<&'static str>,
    rows: Vec<Row>,
    /// Every name's cursor, and those to write with the next commit.
    cursors: HashMap<String, u64>,
    dirty: Vec<String>,
    /// The connection that holds each name, and which open it was.
    holders: HashMap<String, (u64, u64)>,
    epoch: u64,
    /// Events not recorded while the log did not write.
    lost: u64,
    failure: Option<Failure>,
    last_commit: Instant,
    last_commit_at: u64,
    pruned: Option<Instant>,
    ingest: Ingest,
}

/// A pause point of the tests, in a debug build only: with
/// `SKIFF_EVENTS_HOLD=POINT:FILE`, the thread waits at `POINT` while `FILE`
/// is there, and says so with `FILE.held`.
#[cfg(debug_assertions)]
fn hold(point: &str) {
    static HOLD: std::sync::OnceLock<Option<(String, PathBuf)>> = std::sync::OnceLock::new();
    let Some((at, flag)) = HOLD.get_or_init(|| {
        let v = std::env::var("SKIFF_EVENTS_HOLD").ok()?;
        let (at, flag) = v.split_once(':')?;
        Some((at.to_string(), PathBuf::from(flag)))
    }) else {
        return;
    };
    if at != point || !flag.exists() {
        return;
    }
    let _ = std::fs::write(flag.with_extension("held"), point);
    while flag.exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(not(debug_assertions))]
fn hold(_: &str) {}

fn days() -> u32 {
    skiff_core::config::load().map(|c| c.events.days()).unwrap_or(skiff_core::config::EVENT_DAYS)
}

fn size(path: &Path) -> u64 {
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    [path, wal.as_path()].iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum()
}

pub(super) fn run(path: PathBuf, rx: Receiver<Msg>, adopted: bool, started: SyncSender<Start>) {
    let mut w = Writer {
        path,
        db: None,
        why: None,
        off: false,
        retry_at: Instant::now(),
        first: Some(if adopted { DAEMON_RELOADED } else { DAEMON_STARTED }),
        rows: Vec::new(),
        cursors: HashMap::new(),
        dirty: Vec::new(),
        holders: HashMap::new(),
        epoch: 0,
        lost: 0,
        failure: None,
        last_commit: Instant::now(),
        last_commit_at: 0,
        pruned: None,
        ingest: Ingest::new(),
    };
    w.open();
    let _ = started.send(if w.off { Start::Off } else if w.db.is_some() { Start::Ok } else { Start::Degraded });
    drop(started);
    loop {
        let wait = if w.rows.is_empty() && w.dirty.is_empty() { IDLE } else { COMMIT_EVERY.saturating_sub(w.last_commit.elapsed()) };
        match rx.recv_timeout(wait) {
            Ok(m) => {
                w.take(m);
                while w.rows.len() < BATCH {
                    match rx.try_recv() {
                        Ok(m) => w.take(m),
                        Err(_) => break,
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        w.tick();
    }
}

impl Writer {
    /// Opens the file: the four cases of a start, and each later try.
    fn open(&mut self) {
        if self.off {
            return;
        }
        self.retry_at = Instant::now() + RETRY;
        let db = match Db::open(&self.path) {
            Ok(db) => db,
            Err(OpenError::Newer(v)) => {
                tracing::warn!("{} has schema {v}, from a newer skiffd; this skiffd keeps no event log", self.path.display());
                self.off = true;
                self.why = Some(format!("events.db has schema {v}, from a newer skiffd"));
                return;
            }
            Err(OpenError::Cannot(e)) => {
                self.fail(format!("cannot open events.db: {e}"));
                return;
            }
            Err(OpenError::Damaged(e)) => {
                let now = now_ms();
                let aside = format!("{}.bad-{now}", self.path.display());
                tracing::error!("{} is damaged ({e}); moved to {aside}", self.path.display());
                if let Err(e) = std::fs::rename(&self.path, &aside) {
                    self.fail(format!("events.db is damaged, and cannot be moved aside: {e}"));
                    return;
                }
                for ext in ["-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{}{ext}", self.path.display()));
                }
                match Db::open(&self.path) {
                    Ok(db) => {
                        let failure = Failure { at: now, what: "events.db was damaged; a new log started".into(), recovered_at: Some(now), lost: 0 };
                        let _ = db.set_meta(FAILURE, &serde_json::to_string(&failure).unwrap_or_default());
                        db
                    }
                    Err(e) => {
                        self.fail(format!("cannot make a new events.db: {e:?}"));
                        return;
                    }
                }
            }
        };
        let now = now_ms();
        if self.failure.is_none() {
            self.failure = db.meta(FAILURE).and_then(|v| serde_json::from_str(&v).ok());
        }
        self.cursors = db.cursors().into_iter().collect();
        self.dirty.clear();
        // What comes before the events that waited: the gap, then this image's start.
        let mut head = Vec::new();
        if !db.was_clean {
            head.push(Row::new(now, LOG_GAP, json!({ "reason": GAP_UNCLEAN, "lost": "unknown" })));
        }
        if self.why.take().is_some() {
            head.push(Row::new(now, LOG_GAP, json!({ "reason": GAP_DISK, "lost": self.lost })));
            if let Some(f) = self.failure.as_mut().filter(|f| f.recovered_at.is_none()) {
                f.recovered_at = Some(now);
                f.lost = self.lost;
                let _ = db.set_meta(FAILURE, &serde_json::to_string(f).unwrap_or_default());
            }
            tracing::info!("the event log writes again; {} events were not recorded", self.lost);
            self.lost = 0;
        }
        if let Some(kind) = self.first.take() {
            head.push(Row::new(now, kind, json!({ "version": skiff_core::VERSION, "clean": db.was_clean })));
        }
        head.append(&mut self.rows);
        self.rows = head;
        self.db = Some(db);
        self.pruned = None;
    }

    /// The log stops writing: what waits is dropped and counted.
    fn fail(&mut self, what: String) {
        if self.why.is_none() {
            tracing::error!("the event log is degraded: {what}");
            self.failure = Some(Failure { at: now_ms(), what: what.clone(), recovered_at: None, lost: 0 });
        }
        self.why = Some(what);
        self.db = None;
        self.lost += self.rows.len() as u64;
        self.rows.clear();
        self.holders.clear();
        self.epoch += 1;
        self.retry_at = Instant::now() + RETRY;
        publish(0, self.epoch);
    }

    fn take(&mut self, m: Msg) {
        match m {
            Msg::Record(r) => self.record(r),
            Msg::Ask(a) => self.ask(a),
        }
    }

    fn record(&mut self, r: Record) {
        if self.db.is_none() {
            self.lost += 1;
            return;
        }
        let mut row = Row::new(r.at, r.kind, r.data);
        row.session = r.session;
        row.gen = r.gen;
        self.rows.push(row);
    }

    fn tick(&mut self) {
        if self.db.is_none() {
            if !self.off && Instant::now() >= self.retry_at {
                self.open();
            }
            return;
        }
        let dropped = take_dropped();
        if dropped > 0 {
            self.rows.push(Row::new(now_ms(), LOG_GAP, json!({ "reason": GAP_OVERFLOW, "lost": dropped })));
        }
        if (!self.rows.is_empty() || !self.dirty.is_empty()) && self.last_commit.elapsed() >= COMMIT_EVERY {
            self.commit();
        }
        if self.ingest.due() {
            self.ingest();
        }
        if self.pruned.is_none_or(|at| at.elapsed() >= PRUNE_EVERY) {
            self.pruned = Some(Instant::now());
            let before = now_ms().saturating_sub(u64::from(days()) * 24 * 60 * 60 * 1000);
            if let Some(Err(e)) = self.db.as_ref().map(|db| db.prune(before)) {
                tracing::warn!("event log prune: {e}");
            }
        }
    }

    /// One read of the ledger's journal, written with its place in one
    /// transaction.
    fn ingest(&mut self) {
        let Some(db) = self.db.as_mut() else { return };
        let high = db.source(SOURCE).unwrap_or(0);
        let Some(mut batch) = self.ingest.read(high) else { return };
        if batch.rewound {
            batch.rows.push(Row::new(now_ms(), LOG_GAP, json!({ "reason": GAP_LEDGER, "lost": "unknown" })));
        }
        if batch.rows.is_empty() && batch.high == high {
            return;
        }
        hold("ingest");
        match db.commit(&batch.rows, &[], &[(SOURCE, batch.high)], now_ms(), || ()) {
            Ok(head) => {
                self.ingest.wrote(batch.high);
                self.last_commit = Instant::now();
                self.last_commit_at = now_ms();
                publish(head, self.epoch);
            }
            Err(e) => {
                self.ingest.retry();
                self.fail(format!("cannot write events.db: {e}"));
            }
        }
    }

    fn commit(&mut self) {
        let Some(db) = self.db.as_mut() else { return };
        hold("queue");
        let cursors: Vec<(String, u64)> = self.dirty.iter().filter_map(|n| self.cursors.get(n).map(|c| (n.clone(), *c))).collect();
        let began = Instant::now();
        match db.commit(&self.rows, &cursors, &[], now_ms(), || hold("tx")) {
            Ok(head) => {
                tracing::debug!("event log: {} events committed in {} us", self.rows.len(), began.elapsed().as_micros());
                self.rows.clear();
                self.dirty.clear();
                self.last_commit = Instant::now();
                self.last_commit_at = now_ms();
                hold("commit");
                publish(head, self.epoch);
            }
            Err(e) => self.fail(format!("cannot write events.db: {e}")),
        }
    }

    fn ask(&mut self, a: Ask) {
        match a {
            Ask::Open { conn, sub, after, reply } => {
                let _ = reply.send(self.opened(conn, sub, after));
            }
            Ask::Ack { conn, sub, seq, reply } => {
                let _ = reply.send(self.acked(conn, &sub, seq));
            }
            Ask::Read { after, limit, tasks, holder, reply } => {
                let _ = reply.send(self.page(after, limit, &tasks, holder));
            }
            Ask::Status { reply } => {
                let _ = reply.send(self.status());
            }
            Ask::Gone { conn } => self.holders.retain(|_, (c, _)| *c != conn),
            Ask::Close { reply } => {
                self.commit();
                if let Some(db) = self.db.take() {
                    db.close();
                }
                // A reload that fails leaves this image running: the file opens again then.
                self.retry_at = Instant::now() + RETRY;
                self.why = None;
                self.holders.clear();
                self.epoch += 1;
                publish(0, self.epoch);
                let _ = reply.send(());
            }
        }
    }

    fn not_writing(&self) -> String {
        match &self.why {
            Some(why) if self.off => format!("this skiffd keeps no event log: {why}"),
            Some(why) => format!("the event log is degraded: {why}"),
            None => "the event log is closed".into(),
        }
    }

    fn opened(&mut self, conn: u64, sub: Option<String>, after: Option<After>) -> Result<Opened, String> {
        let why = self.not_writing();
        let Some(db) = self.db.as_ref() else { return Err(why) };
        if sub.as_deref().is_some_and(|n| n.is_empty() || n.len() > 64) {
            return Err("a subscription name has 1 to 64 characters".into());
        }
        let (head, oldest) = (db.head, db.oldest());
        let stored = sub.as_ref().and_then(|n| self.cursors.get(n).copied());
        // `None`: the cursor names no event of this log.
        let asked: Option<u64> = match after {
            None => Some(stored.unwrap_or(head)),
            Some(After::Seq(n)) => Some(n),
            Some(After::Kept { log, seq, id }) => {
                let same = log == db.log && (seq == 0 || id.is_none() || db.id_at(seq) == id);
                same.then_some(seq)
            }
        };
        // The next event after the cursor is still kept, or the cursor is the head.
        let kept = |n: u64| n == head || (n < head && oldest > 0 && n + 1 >= oldest);
        let (cursor, state) = match asked.filter(|n| kept(*n)) {
            Some(n) => (n, OK),
            None => (head, RESET),
        };
        self.epoch += 1;
        if let Some(name) = sub {
            if stored != Some(cursor) {
                self.cursors.insert(name.clone(), cursor);
                self.dirty.push(name.clone());
            }
            self.holders.insert(name, (conn, self.epoch));
            // The connection that held the name reads again and finds it taken.
            publish(head, self.epoch);
        }
        Ok(Opened { log: db.log.clone(), head, oldest, cursor, state, epoch: self.epoch })
    }

    fn acked(&mut self, conn: u64, sub: &str, seq: u64) -> Result<(), String> {
        let Some(db) = self.db.as_ref() else { return Err(self.not_writing()) };
        if self.holders.get(sub).map(|h| h.0) != Some(conn) {
            return Err(format!("this connection does not hold the subscription {sub}"));
        }
        let seq = seq.min(db.head);
        let cursor = self.cursors.entry(sub.to_string()).or_insert(0);
        if seq > *cursor {
            *cursor = seq;
            if !self.dirty.iter().any(|n| n == sub) {
                self.dirty.push(sub.to_string());
            }
        }
        Ok(())
    }

    fn page(&self, after: u64, limit: usize, tasks: &[String], holder: Option<(String, u64, u64)>) -> Result<Page, String> {
        let Some(db) = self.db.as_ref() else { return Err(self.not_writing()) };
        if let Some((name, conn, epoch)) = holder {
            if self.holders.get(&name) != Some(&(conn, epoch)) {
                return Err(format!("another connection holds the subscription {name}"));
            }
        }
        let events = db.read(after, limit.clamp(1, READ_MAX), tasks).map_err(|e| format!("read events.db: {e}"))?;
        Ok(Page { log: db.log.clone(), head: db.head, oldest: db.oldest(), oldest_at: db.oldest_at(), events })
    }

    fn status(&mut self) -> LogStatus {
        let free = self.path.parent().and_then(skiff_core::state::free_bytes);
        let Some(db) = self.db.as_ref() else {
            return LogStatus {
                state: if self.off { OFF } else { DEGRADED }.into(),
                why: Some(self.why.clone().unwrap_or_else(|| "the event log is closed".into())),
                free,
                failure: self.failure.clone(),
                ..Default::default()
            };
        };
        hold("probe");
        if let Err(e) = db.probe(now_ms()) {
            self.fail(format!("cannot write events.db: {e}"));
            return self.status();
        }
        let head = db.head;
        let mut subs: Vec<SubStatus> = self
            .cursors
            .iter()
            .map(|(name, cursor)| SubStatus { name: name.clone(), cursor: *cursor, lag: head.saturating_sub(*cursor), held: self.holders.contains_key(name) })
            .collect();
        subs.sort_by(|a, b| a.name.cmp(&b.name));
        LogStatus {
            state: OK.into(),
            why: None,
            log: db.log.clone(),
            head,
            oldest: db.oldest(),
            bytes: size(&self.path),
            free,
            last_commit_at: self.last_commit_at,
            subs,
            failure: self.failure.clone(),
            ingest: self.ingest.status.clone(),
        }
    }
}

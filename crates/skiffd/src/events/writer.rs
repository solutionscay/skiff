//! The events thread: the only code that touches `events.db`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender},
    time::{Duration, Instant},
};

use serde_json::json;
use skiff_core::{
    events::{After, Failure, LogStatus, SubStatus, DAEMON_RELOADED, DAEMON_STARTED, DEGRADED, GAP_DISK, GAP_LEDGER, GAP_OVERFLOW, GAP_UNCLEAN, LOG_GAP, LOW, OFF, OK, READ_MAX, RESET},
    state::{free_bytes, LOW_BYTES},
    session::now_ms,
};

use super::{
    db::{is_full, is_io, Db, OpenError, Row},
    ingest::{Ingest, SOURCE},
    publish, take_dropped, Ask, Msg, Opened, Page, Record,
};

/// At most one commit in this time under load.
const COMMIT_EVERY: Duration = Duration::from_millis(20);
/// The most events in one commit.
const BATCH: usize = 4096;
/// How often a log that does not write is tried again.
const RETRY: Duration = Duration::from_secs(10);
const PRUNE_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const FAILURE: &str = "failure";
/// How often the free space of the state folder is read.
const SPACE_EVERY: Duration = Duration::from_secs(10);
/// The reserve: a file of written zeros beside the log. The thread deletes
/// it when the disk is full, so the log has room for its next writes.
const RESERVE: &str = "events.reserve";
const RESERVE_BYTES: u64 = 8 * 1024 * 1024;
/// Under this much free space an I/O error of the log is the full disk.
const FULL_BYTES: u64 = 1024 * 1024;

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
    /// Why the log does not write. With `off` set it is never tried again.
    /// It stays after the file opens again, until a commit works.
    why: Option<String>,
    /// The file opened one time in this process: a later open is this
    /// thread's own, and what it lost is counted.
    opened: bool,
    /// The free space of the state folder, and when it was read.
    free: Option<u64>,
    space_at: Option<Instant>,
    /// The reserve was spent on a full disk, and is not written again yet.
    spent: bool,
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

/// A failure of the tests, in a debug build only: with
/// `SKIFF_EVENTS_FAIL=STEP:FILE`, the step `STEP` fails with `SQLITE_FULL`
/// while `FILE` exists. The steps: `commit` and `probe`.
#[cfg(debug_assertions)]
fn failure_flag(step: &str) -> Option<&'static Path> {
    static FAIL: std::sync::OnceLock<Option<(String, PathBuf)>> = std::sync::OnceLock::new();
    let (at, flag) = FAIL
        .get_or_init(|| {
            let v = std::env::var("SKIFF_EVENTS_FAIL").ok()?;
            let (at, flag) = v.split_once(':')?;
            Some((at.to_string(), PathBuf::from(flag)))
        })
        .as_ref()?;
    (at == step && flag.exists()).then_some(flag)
}

#[cfg(debug_assertions)]
fn injected(step: &str) -> Option<rusqlite::Error> {
    failure_flag(step).map(|_| rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL), None))
}

#[cfg(not(debug_assertions))]
fn injected(_: &str) -> Option<rusqlite::Error> {
    None
}

/// Writes the reserve: real zeros, synced, so the disk gives the blocks now.
fn write_reserve(file: &Path) -> std::io::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(file)?;
    let zeros = [0u8; 64 * 1024];
    let mut left = RESERVE_BYTES as usize;
    while left > 0 {
        let n = left.min(zeros.len());
        f.write_all(zeros.get(..n).unwrap_or(&zeros))?;
        left -= n;
    }
    f.sync_all()
}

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
        opened: false,
        free: None,
        space_at: None,
        spent: false,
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
        let message = match w.deadline() {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match message {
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
    fn deadline(&self) -> Option<Instant> {
        if self.off {
            return None;
        }
        let now = Instant::now();
        let space = self.space_at.map_or(now, |at| at + SPACE_EVERY);
        if self.db.is_none() {
            return Some(space.min(self.retry_at));
        }
        let prune = self.pruned.map_or(now, |at| at + PRUNE_EVERY);
        let mut next = space.min(prune);
        if let Some(at) = self.ingest.deadline() {
            next = next.min(at);
        }
        if !self.rows.is_empty() || !self.dirty.is_empty() || self.why.is_some() {
            next = next.min(self.last_commit + COMMIT_EVERY);
        }
        Some(next)
    }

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
        // Another run of skiffd did not close the file. This thread's own
        // failed write is not that: it counted what it lost.
        if !db.was_clean && !self.opened {
            head.push(Row::new(now, LOG_GAP, json!({ "reason": GAP_UNCLEAN, "lost": "unknown" })));
        }
        self.opened = true;
        if let Some(kind) = self.first.take() {
            head.push(Row::new(now, kind, json!({ "version": skiff_core::VERSION, "clean": db.was_clean })));
        }
        head.append(&mut self.rows);
        self.rows = head;
        self.db = Some(db);
        self.pruned = None;
        // With a failure before it, the next commit says the gap. It proves that the log writes.
        self.last_commit = Instant::now().checked_sub(COMMIT_EVERY).unwrap_or_else(Instant::now);
    }

    /// The free space, read each [`SPACE_EVERY`], and the reserve: written
    /// while the log writes and the disk has room for it above the floor.
    fn space(&mut self) {
        if self.off || self.space_at.is_some_and(|at| at.elapsed() < SPACE_EVERY) {
            return;
        }
        self.space_at = Some(Instant::now());
        let Some(dir) = self.path.parent() else { return };
        self.free = free_bytes(dir);
        let reserve = dir.join(RESERVE);
        let whole = std::fs::metadata(&reserve).is_ok_and(|m| m.len() == RESERVE_BYTES);
        // At the start it is written when it fits. After it was spent, when
        // the free space is back above the floor with the reserve in it.
        let need = if self.spent { LOW_BYTES } else { FULL_BYTES } + RESERVE_BYTES;
        if whole || self.db.is_none() || self.why.is_some() || self.free.is_none_or(|f| f < need) {
            return;
        }
        self.spent = false;
        if let Err(e) = write_reserve(&reserve) {
            let _ = std::fs::remove_file(&reserve);
            tracing::warn!("event log: the reserve was not written: {e}");
        }
    }

    /// `e` is the full disk: `SQLITE_FULL`, or an I/O error with almost no
    /// free space.
    fn full(&self, e: &rusqlite::Error) -> bool {
        is_full(e) || (is_io(e) && self.path.parent().and_then(free_bytes).is_some_and(|f| f < FULL_BYTES))
    }

    /// The disk is full: the reserve goes, the WAL is cut, and the events
    /// past the retention go. The caller then tries its write again.
    fn make_room(&mut self) {
        if let Some(dir) = self.path.parent() {
            if std::fs::remove_file(dir.join(RESERVE)).is_ok() {
                self.spent = true;
                tracing::warn!("the disk that holds {} is full: the reserve is spent", self.path.display());
            }
        }
        if let Some(db) = self.db.as_ref() {
            db.fold();
            let _ = db.prune(now_ms().saturating_sub(u64::from(days()) * 24 * 60 * 60 * 1000));
            db.fold();
        }
        self.space_at = None;
    }

    /// One write of the log, tried a second time after [`Self::make_room`]
    /// when the disk is full. `Err`: why the log does not write.
    fn guarded<T>(&mut self, step: &str, write: impl Fn(&mut Db) -> rusqlite::Result<T>) -> Result<T, String> {
        let once = |w: &mut Self| -> rusqlite::Result<T> {
            if let Some(e) = injected(step) {
                return Err(e);
            }
            let Some(db) = w.db.as_mut() else { return Err(rusqlite::Error::InvalidQuery) };
            write(db)
        };
        let e = match once(self) {
            Ok(done) => return Ok(done),
            Err(e) => e,
        };
        if !self.full(&e) {
            return Err(format!("cannot write events.db: {e}"));
        }
        self.make_room();
        once(self).map_err(|_| format!("the disk that holds {} is full", self.path.display()))
    }

    /// One transaction of events, cursors and places.
    fn write(&mut self, rows: &[Row], cursors: &[(String, u64)], sources: &[(&str, i64)], hold: fn()) -> Result<u64, String> {
        self.guarded("commit", |db| db.commit(rows, cursors, sources, now_ms(), hold))
    }

    /// A commit worked after a failure: the log writes again.
    fn recovered(&mut self) {
        if self.why.take().is_none() {
            return;
        }
        if let Some(f) = self.failure.as_mut().filter(|f| f.recovered_at.is_none()) {
            f.recovered_at = Some(now_ms());
            f.lost = self.lost;
            if let Some(db) = self.db.as_ref() {
                let _ = db.set_meta(FAILURE, &serde_json::to_string(f).unwrap_or_default());
            }
        }
        tracing::info!("the event log writes again; {} events were not recorded", self.lost);
        self.lost = 0;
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
        self.space();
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
        if (!self.rows.is_empty() || !self.dirty.is_empty() || self.why.is_some()) && self.last_commit.elapsed() >= COMMIT_EVERY {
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
        let Some(db) = self.db.as_ref() else { return };
        let high = db.source(SOURCE).unwrap_or(0);
        let Some(mut batch) = self.ingest.read(high) else { return };
        if batch.rewound {
            batch.rows.push(Row::new(now_ms(), LOG_GAP, json!({ "reason": GAP_LEDGER, "lost": "unknown" })));
        }
        if batch.rows.is_empty() && batch.high == high {
            return;
        }
        hold("ingest");
        match self.write(&batch.rows, &[], &[(SOURCE, batch.high)], || ()) {
            Ok(head) => {
                self.ingest.wrote(batch.high);
                self.last_commit = Instant::now();
                self.last_commit_at = now_ms();
                publish(head, self.epoch);
            }
            Err(e) => {
                self.ingest.retry();
                self.fail(e);
            }
        }
    }

    fn commit(&mut self) {
        if self.db.is_none() {
            return;
        }
        hold("queue");
        let cursors: Vec<(String, u64)> = self.dirty.iter().filter_map(|n| self.cursors.get(n).map(|c| (n.clone(), *c))).collect();
        let began = Instant::now();
        let mut rows = std::mem::take(&mut self.rows);
        // After a failure the first commit says the gap, with the count. It is not one of the events that wait.
        let gap = self.why.is_some();
        if gap {
            rows.insert(0, Row::new(now_ms(), LOG_GAP, json!({ "reason": GAP_DISK, "lost": self.lost })));
        }
        match self.write(&rows, &cursors, &[], || hold("tx")) {
            Ok(head) => {
                tracing::debug!("event log: {} events committed in {} us", rows.len(), began.elapsed().as_micros());
                self.recovered();
                self.dirty.clear();
                self.last_commit = Instant::now();
                self.last_commit_at = now_ms();
                hold("commit");
                publish(head, self.epoch);
            }
            Err(e) => {
                rows.drain(..usize::from(gap));
                self.rows = rows;
                self.fail(e);
                // Record a failed recovery commit without pausing the writer.
                #[cfg(debug_assertions)]
                if gap {
                    if let Some(flag) = failure_flag("commit") {
                        let _ = std::fs::File::create_new(flag.with_extension("retried"));
                    }
                }
            }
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
        let free = self.path.parent().and_then(free_bytes);
        // A file that opened again after a failure does not count until a commit works.
        if self.db.is_none() || self.why.is_some() {
            return LogStatus {
                state: if self.off { OFF } else { DEGRADED }.into(),
                why: Some(self.why.clone().unwrap_or_else(|| "the event log is closed".into())),
                free,
                failure: self.failure.clone(),
                ..Default::default()
            };
        }
        hold("probe");
        if let Err(e) = self.guarded("probe", |db| db.probe(now_ms())) {
            self.fail(e);
            return self.status();
        }
        let Some(db) = self.db.as_ref() else { return self.status() };
        let head = db.head;
        let mut subs: Vec<SubStatus> = self
            .cursors
            .iter()
            .map(|(name, cursor)| SubStatus { name: name.clone(), cursor: *cursor, lag: head.saturating_sub(*cursor), held: self.holders.contains_key(name) })
            .collect();
        subs.sort_by(|a, b| a.name.cmp(&b.name));
        LogStatus {
            state: if free.is_some_and(|f| f < LOW_BYTES) { LOW } else { OK }.into(),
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

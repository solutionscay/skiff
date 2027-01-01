//! The long-running process: the lock, the build handover, the event loop, the ledger reads, routing and delivery.
use super::model::{message, Options};
use super::state::{heard, on_socket, recovery_text, report, Delivery, Facts, Watcher};
use super::terminal::desktop_notify;
use super::{log, not_the_agent, LOCK_WAIT, RECONNECT_LIMIT, SETTLE, TICK};
use crate::{ledger, print, sessions};
use anyhow::Context;
use anyhow::{bail, Result};
use skiff_client::Client;
use skiff_core::events::{LogMessage, LOG_GAP, RESET, TASK_CHANGED};
use skiff_core::protocol::{Request, Response};
use skiff_core::session::{now_ms, SessionInfo, SessionState};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::mpsc;
use tokio::time::{interval, sleep, Instant, MissedTickBehavior};

pub(super) async fn run(socket: &Path, o: Options) -> Result<i32> {
    // Another socket never follows the live agent's ledger.
    if let Some(dir) = ledger::path()?.parent() {
        skiff_client::skipper::refuse_live_folder(dir)?;
    }
    // Checked before the lock, so a stray watcher never holds the lock that
    // the agent's watcher needs.
    if let Ok(c) = Client::connect(socket).await {
        let known = matches!(c.request(Request::Ping).await, Ok(Response::Pong { protocol, .. }) if protocol >= 27);
        let all = sessions::sorted(&c).await?;
        if let Some(refusal) = not_the_agent(&all, &o.skipper, known) {
            eprintln!("{refusal}");
            return Ok(2);
        }
        // The app starts the agent without `skiff skipper`: its watcher records the owner.
        if let Some(s) = all.iter().find(|s| s.coordinator && s.state != SessionState::Done) {
            if let Err(e) = ledger::claim(socket, &s.id) {
                log(format!("{e:#}"));
            }
        }
    }
    let Some(_lock) = lock(socket).await? else {
        log("another watcher runs for this daemon");
        return Ok(0);
    };
    log(format!("watching for {}", o.skipper));
    // The journal goes by age. A ledger that is not there yet has none.
    if let Some(file) = ledger::path().ok().filter(|f| f.exists()) {
        if let Err(e) = skiff_client::ledger::open_write(&file).and_then(|db| skiff_client::ledger::prune_journal(&db)) {
            log(format!("cannot prune the ledger's journal: {e:#}"));
        }
    }
    let mut ws = Watchers::default();
    let mut reader = None;
    let mut build = Build::now();
    let mut lost: Option<Instant> = None;
    loop {
        if let Ok(c) = Client::connect(socket).await {
            lost = None;
            // A new connection has no registration yet.
            for w in ws.values_mut() {
                w.sent = None;
                w.unregistered = false;
            }
            match follow(&c, &o, &mut ws, &mut reader, &mut build).await {
                Ok(code) => return Ok(code),
                Err(e) => log(format!("lost skiffd: {e:#}")),
            }
        }
        let since = *lost.get_or_insert_with(Instant::now);
        if since.elapsed() > RECONNECT_LIMIT {
            log("skiffd did not come back");
            return Ok(1);
        }
        sleep(Duration::from_secs(1)).await;
    }
}

/// The lock beside the socket. It frees itself when the process ends, however
/// it ends. `None` when another watcher keeps it past [`LOCK_WAIT`].
pub(super) async fn lock(socket: &Path) -> Result<Option<File>> {
    let path = socket.with_extension("watch.lock");
    let f = skiff_core::private_file::open_lock(&path)
        .with_context(|| format!("open {}", path.display()))?;
    let until = Instant::now() + LOCK_WAIT;
    loop {
        match f.try_lock() {
            Ok(()) => {
                // The app reads who holds the lock, to tell a watcher that did
                // not register and to restart it. Not fatal: the lock still works.
                let mut f = f;
                if let Err(e) = skiff_client::skipper::write_holder(&mut f, socket) {
                    log(format!("cannot write the watch lock: {e:#}"));
                }
                return Ok(Some(f));
            }
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => sleep(Duration::from_millis(250)).await,
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => return Err(e).with_context(|| format!("lock {}", path.display())),
        }
    }
}

/// One watcher per coordinator, by owner: [`ledger::GRAND`], or a project.
pub(super) type Watchers = HashMap<String, Watcher>;

/// The `skiff` file this watcher runs, as it was at the start. A build or an
/// update puts a new file at the path, and the running watcher keeps the old
/// code: its rules, such as who owns a row, fall behind the ledger. It then
/// runs the new file in its place, with the same arguments.
pub(super) struct Build {
    pub(super) path: PathBuf,
    pub(super) stamp: Stamp,
}

/// Device, inode and change time.
pub(super) type Stamp = (u64, u64, Option<std::time::SystemTime>);

impl Build {
    pub(super) fn now() -> Option<Build> {
        let path = std::env::current_exe().ok()?;
        let stamp = Self::stamp(&path)?;
        Some(Build { path, stamp })
    }

    #[cfg(unix)]
    pub(super) fn stamp(path: &Path) -> Option<Stamp> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path).ok()?;
        Some((m.dev(), m.ino(), m.modified().ok()))
    }

    /// Windows keeps a running file: no new build comes while it runs.
    #[cfg(not(unix))]
    pub(super) fn stamp(_: &Path) -> Option<Stamp> {
        None
    }

    /// Another file is at the path, written [`SETTLE`] ago or more.
    pub(super) fn replaced(&self) -> bool {
        Self::stamp(&self.path).is_some_and(|s| s != self.stamp && s.2.and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= SETTLE))
    }

    /// Runs the new file in this process. The lock closes with the old
    /// program, and the new one takes it. Returns only on a failure.
    #[cfg(unix)]
    fn take_over(&self) -> std::io::Error {
        use std::os::unix::process::CommandExt;
        std::process::Command::new(&self.path).args(std::env::args_os().skip(1)).exec()
    }

    #[cfg(not(unix))]
    fn take_over(&self) -> std::io::Error {
        std::io::Error::other("not on this system")
    }
}

/// One connection: a step on each event and each tick.
async fn follow(c: &Client, o: &Options, ws: &mut Watchers, reader: &mut Option<Reader>, build: &mut Option<Build>) -> Result<i32> {
    // Listen before the first read, so no change falls between the two.
    let mut events = c.events();
    let mut tick = interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // An event only wakes the step. The step reads the list and the
    // ledger again, and skiffd counts each pane's turns, so a lost event
    // loses nothing.
    let lagged = |n: u64| log(format!("lagged: {n} events from skiffd were lost; the next read has their result"));
    // A skiffd of another protocol counts no turns, or counts them another
    // way: its sessions would give wrong facts. The watcher tells nothing
    // until the matching skiffd is there; a reload closes this connection.
    let speaks = match c.request(Request::Ping).await {
        Ok(Response::Pong { protocol, .. }) => protocol,
        _ => 0,
    };
    let matching = skiff_core::compatible_protocol(speaks);
    if !matching {
        log(format!("skiffd speaks protocol {speaks}, and this watcher speaks {}: it tells nothing until a compatible skiffd runs", skiff_core::PROTOCOL));
    }
    // The wake is the event log when skiffd keeps one: a change that came
    // while this watcher was away is still there. Without it, or while it
    // does not serve, the wake is the broadcast, as before the log.
    let mut pages = None;
    let mut retry = Instant::now();
    let mut ack: Option<u64> = None;
    loop {
        if let Some(b) = build.as_ref().filter(|b| b.replaced()) {
            log(format!("{} is a new build: it takes over", b.path.display()));
            let e = b.take_over();
            log(format!("cannot run the new build: {e}"));
            *build = None;
        }
        if pages.is_none() && matching && Instant::now() >= retry {
            retry = Instant::now() + LOG_RETRY;
            pages = open_log(c).await;
        }
        if matching {
            if let Some(code) = step(c, o, ws, reader).await? {
                return Ok(code);
            }
        }
        // The step read the state the page's events made: they are processed.
        if let Some(seq) = ack.take() {
            if let Err(e) = c.events_ack(SUB, seq).await {
                log(format!("event log: {e:#}. The wake is the broadcast"));
                pages = None;
            }
        }
        'wake: loop {
            let page = async {
                match pages.as_mut() {
                    Some(p) => p.recv().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                m = page => match m {
                    Some(LogMessage::Log { events, .. }) => {
                        ack = events.last().map(|e| e.seq);
                        // A ledger change alone starts no step. A step right
                        // after a send reads the pane before its turn starts,
                        // and would tell it as idle. The tick reads the ledger.
                        if events.iter().all(|e| e.kind == TASK_CHANGED) {
                            if let Some(seq) = ack.take() {
                                if c.events_ack(SUB, seq).await.is_ok() {
                                    continue 'wake;
                                }
                                pages = None;
                            }
                        }
                        // Events are missing before a gap. The step reads the
                        // whole state, so nothing is lost; the log is opened again.
                        if events.iter().any(|e| e.kind == LOG_GAP) {
                            log("event log: a gap. The wake is the broadcast".to_string());
                            pages = None;
                        }
                    }
                    Some(LogMessage::LogClosed { .. }) | None => {
                        if c.is_closed() {
                            bail!("skiffd closed the connection");
                        }
                        log("event log: closed. The wake is the broadcast".to_string());
                        pages = None;
                    }
                },
                e = events.recv() => {
                    match e {
                        Err(RecvError::Closed) => bail!("skiffd closed the connection"),
                        Ok(_) => {}
                        Err(RecvError::Lagged(n)) if pages.is_none() => lagged(n),
                        Err(RecvError::Lagged(_)) => {}
                    }
                    // One step reads everything, so a burst counts once.
                    loop {
                        match events.try_recv() {
                            Ok(_) => {}
                            Err(TryRecvError::Lagged(n)) if pages.is_none() => lagged(n),
                            Err(TryRecvError::Lagged(_)) => {}
                            Err(TryRecvError::Closed) => bail!("skiffd closed the connection"),
                            Err(TryRecvError::Empty) => break,
                        }
                    }
                    // With the log as the wake, the broadcast only tells that
                    // the connection closed.
                    if pages.is_some() {
                        continue 'wake;
                    }
                }
                _ = tick.tick() => {}
            }
            break;
        }
    }
}

/// Kept across daemon reconnects. A new ledger file starts with an empty cache.
struct Reader {
    file: PathBuf,
    identity: Option<(u64, u64)>,
    db: rusqlite::Connection,
    snapshot: Option<Snapshot>,
    observed: HashSet<(i64, String)>,
    idle: Option<(Vec<SessionInfo>, String)>,
}

struct Snapshot {
    key: (i64, u64),
    tasks: Vec<ledger::Row>,
    gone: Vec<ledger::Row>,
    handed: Vec<ledger::Row>,
    /// The agent steps of schedules that do not report to Admiral.
    quiet: HashSet<String>,
    plans: Vec<ledger::Row>,
    ready: Vec<ledger::Ready>,
}

impl Reader {
    fn current<'a>(slot: &'a mut Option<Self>, file: &Path) -> Result<Option<&'a mut Self>> {
        if !file.try_exists()? {
            *slot = None;
            return Ok(None);
        }
        let identity = ledger::identity(file);
        if slot.as_ref().is_none_or(|r| r.file != file || r.identity != identity) {
            let db = ledger::open_at(file)?;
            *slot = Some(Self { file: file.to_owned(), identity, db, snapshot: None, observed: HashSet::new(), idle: None });
        }
        Ok(slot.as_mut())
    }

    fn refresh(&mut self, all: &[SessionInfo], gap: bool, here: &Path) -> Result<()> {
        use std::hash::{Hash, Hasher};
        let mut sessions = std::collections::hash_map::DefaultHasher::new();
        gap.hash(&mut sessions);
        for s in all {
            s.id.hash(&mut sessions);
            std::mem::discriminant(&s.state).hash(&mut sessions);
        }
        // Only compare versions read on this connection. Record the version before
        // the queries so a concurrent commit always invalidates the next step.
        let version = self.db.pragma_query_value(None, "data_version", |r| r.get(0))?;
        let key = (version, sessions.finish());
        if self.snapshot.as_ref().is_none_or(|s| s.key != key) {
            self.idle = None;
            if !gap {
                let swept = ledger::sweep_in(&mut self.db, here, all)?;
                for r in swept.gone {
                    log(format!("task {} is done: its pane {} is gone", r.uid, print::short_id(r.pane_id.as_deref().unwrap_or(""))));
                }
                for r in swept.closed {
                    log(format!("closed {} {}: every task in it is closed", r.kind, r.uid));
                }
            }
            let tx = self.db.transaction()?;
            let snapshot = Snapshot {
                key,
                tasks: ledger::open_tasks_in(&tx)?,
                gone: ledger::gone_unreported(&tx)?,
                handed: ledger::handed_back(&tx)?,
                quiet: ledger::quiet_steps(&tx)?,
                plans: ledger::plan_tasks(&tx)?,
                ready: ledger::handoffs_ready_in(&tx)?,
            };
            tx.commit()?;
            self.snapshot = Some(snapshot);
        }
        Ok(())
    }
}

/// The watcher's subscription to the event log.
const SUB: &str = "watcher";
/// How long the broadcast is the wake before the log is tried again.
const LOG_RETRY: Duration = Duration::from_secs(60);

/// Holds the subscription. `None`: skiffd keeps no log, the log does not
/// serve now, or the cursor named no event of it; the next try is a new open.
async fn open_log(c: &Client) -> Option<mpsc::UnboundedReceiver<LogMessage>> {
    if !c.has_events().await.unwrap_or(false) {
        return None;
    }
    match c.events_open(Some(SUB), None).await {
        Ok((o, pages)) if o.state == RESET => {
            log("event log: reset. The wake is the broadcast".to_string());
            drop(pages);
            None
        }
        Ok((_, pages)) => Some(pages),
        Err(e) => {
            log(format!("event log: {e:#}. The wake is the broadcast"));
            None
        }
    }
}

/// The live coordinators, each with its owner: the grand Skipper first, then
/// each project Skipper.
pub(super) fn targets(all: &[SessionInfo]) -> Vec<(String, &SessionInfo)> {
    let live = |s: &&SessionInfo| s.state != SessionState::Done;
    let grand = all.iter().filter(live).find(|s| s.coordinator).map(|s| (ledger::GRAND.to_string(), s));
    let projects = all.iter().filter(live).filter(|s| !s.coordinator).filter_map(|s| s.skipper.clone().map(|p| (p, s)));
    grand.into_iter().chain(projects).collect()
}

/// Reads the ledger and the session list, tells what is new, and delivers
/// each coordinator's held lines when it can take them. Each line goes to
/// the coordinator that owns the task. `Some` stops the watcher.
async fn step(c: &Client, o: &Options, ws: &mut Watchers, reader: &mut Option<Reader>) -> Result<Option<i32>> {
    let list = c.session_list().await?;
    // The daemon says a missing session means nothing: no sweep, and no "gone" line.
    let gap = list.gap();
    let all = sessions::in_order(list.sessions);
    let targets = targets(&all);
    if targets.is_empty() {
        log("no Skipper runs");
        return Ok(Some(0));
    }
    // A coordinator that ended starts over when one comes back.
    ws.retain(|k, w| targets.iter().any(|(o, s)| o == k && w.skipper.as_deref() == Some(s.id.as_str())));
    for (owner, s) in &targets {
        ws.entry(owner.clone()).or_default().skipper = Some(s.id.clone());
    }
    // Each coordinator's own watcher registers on its own session, so the
    // app shows each Skipper's row from its own registration.
    for (owner, s) in &targets {
        ws.get_mut(owner).expect("added above").register(c, &s.id).await?;
    }
    // A read that fails (the file busy past its timeout) skips this step: the
    // next tick reads again. An empty list would forget the open panes.
    let here = skiff_core::state::socket();
    let unknown = |r: &ledger::Row| gap.is_some() && r.pane_id.as_deref().is_some_and(|p| !all.iter().any(|s| s.id.starts_with(p)));
    let read = ledger::path().and_then(|file| Reader::current(reader, &file)).and_then(|reader| {
        let Some(reader) = reader else { return Ok(None) };
        reader.refresh(&all, gap.is_some(), &here)?;
        Ok(Some(reader))
    });
    let reader = match read {
        Ok(Some(reader)) => reader,
        Ok(None) => return Ok(None),
        Err(e) => {
            // Retry the whole read after a failure, including watcher registration.
            *reader = None;
            log(format!("cannot read the ledger: {e:#}"));
            for (owner, s) in &targets {
                let w = ws.get_mut(owner).expect("added above");
                w.after_ledger(Err(&format!("{e:#}")));
                w.register(c, &s.id).await?;
            }
            return Ok(None);
        }
    };
    let fleet = targets.iter().any(|(owner, _)| skiff_client::skipper::scope_fleet(owner).is_some());
    let config = if fleet { skiff_core::config::file_stamp(&skiff_core::config::config_path()) } else { String::new() };
    if reader.idle.as_ref().is_some_and(|(last, stamp)| last == &all && stamp == &config) {
        return Ok(None);
    }
    reader.idle = None;
    let snapshot = reader.snapshot.as_ref().expect("refresh loaded the snapshot");
    let mut complete = true;
    let (mut tasks, line) = on_socket(snapshot.tasks.clone(), &here);
    tasks.retain(|r| !unknown(r));
    let w = ws.values_mut().next().expect("a target");
    if line != w.elsewhere {
        if !line.is_empty() { log(&line); }
        w.elsewhere = line;
    }
    // Sessions were sampled before the ledger. A send can have inserted
    // a pending task or finished meanwhile, with the previous turn still
    // idle in that sample. Require a session observation after the send
    // lock is free. Keep existing notices intact until the next wake.
    let mut observed = HashSet::new();
    let mut defer = HashSet::new();
    for t in &tasks {
        let Some(pane) = t.pane_id.as_deref() else { continue };
        let key = (t.id, t.state.clone());
        if !reader.observed.contains(&key) && matches!(t.state.as_str(), "pending" | "sent") {
            if let Some(s) = all.iter().find(|s| s.id == pane && s.state == SessionState::Idle) {
                defer.insert(ledger::outbox::turn_key(s));
                defer.insert(ledger::outbox::after_prompt_key(s));
                defer.insert(ledger::outbox::pending_key(s, &t.uid));
                complete = false;
                if ledger::sending(&reader.file, pane).unwrap_or_else(|e| {
                    log(format!("cannot check the send lock: {e:#}"));
                    false
                }) {
                    continue;
                }
            }
        }
        observed.insert(key);
    }
    reader.observed = observed;
    let gone = on_socket(snapshot.gone.clone(), &here).0;
    let handed = &snapshot.handed;
    let mut plan_rows = snapshot.plans.clone();
    for r in &mut plan_rows { r.elsewhere = r.socket_other_than(&here).is_some() || unknown(r); }
    let ready: Vec<_> = snapshot.ready.iter().filter(|r| r.row.socket_other_than(&here).is_none()).cloned().collect();
    let db = &mut reader.db;
    // The one-time lines of a run: notes in the outbox, told once.
    let mut notes: Vec<(String, String)> = Vec::new();
    if let Some(w) = ws.get_mut(ledger::GRAND) {
        if !w.counted {
            match ledger::unreported(db, ledger::GRAND) {
                Ok(n) => notes.extend(w.count_unreported(n).map(|l| (ledger::GRAND.to_string(), l))),
                Err(e) => { complete = false; log(format!("cannot count the done tasks not reported: {e:#}")); }
            }
        }
    }
    if let Some(why) = &gap {
        log(why);
        for (owner, w) in ws.iter_mut().filter(|(_, w)| !w.told_gap) {
            w.told_gap = true;
            notes.push((owner.clone(), why.clone()));
        }
    }
    if fleet {
        match skiff_core::config::load() {
            Ok(cfg) => {
                for (owner, _) in &targets {
                    let Some(fleet) = skiff_client::skipper::scope_fleet(owner) else { continue };
                    let now = skiff_client::skipper::fleet_projects(&cfg, fleet).into_iter().map(|p| p.name.clone()).collect();
                    if let Some(line) = ws.get_mut(owner).expect("added above").fleet_is(fleet, now) {
                        notes.push((owner.clone(), line));
                        if let Err(e) = skiff_client::skipper::write_fleet(&cfg, fleet) {
                            complete = false;
                            log(format!("cannot write the {fleet} Skipper's SKIPPER.md: {e:#}"));
                        }
                    }
                }
            }
            Err(e) => { complete = false; log(format!("cannot read the fleets: {e:#}")); }
        }
    }
    for (owner, line) in &notes {
        if let Err(e) = ledger::outbox::note(db, owner, line) {
            complete = false;
            log(format!("cannot leave a line for the {owner} Skipper: {e:#}"));
        }
    }
    // Each Skipper's facts, read now, made the keyed rows of its outbox.
    let (told, told_handed) = heard(&tasks, handed, &snapshot.quiet, &all);
    for (owner, mut facts) in route(ws, &targets, &told, &gone, &told_handed, &plan_rows, &ready, &all) {
        let w = ws.get_mut(&owner).expect("added above");
        let to = if owner == ledger::GRAND { String::new() } else { format!(" (to the {owner} Skipper)") };
        facts.tell.retain(|f| !defer.contains(&f.key));
        facts.keep.extend(defer.iter().cloned());
        let mut tell: Vec<(String, String)> = facts.tell.iter().map(|f| (f.key.clone(), f.text.clone())).collect();
        // A Skipper that started again: what it took and did not act on
        // waits again, and one notice lists its open work.
        if let Some((_, s)) = targets.iter().find(|(o, _)| *o == owner) {
            let mine = |rows: &[ledger::Row]| rows.iter().filter(|r| r.owner == owner).cloned().collect::<Vec<_>>();
            let handed = if owner == ledger::GRAND { handed.clone() } else { Vec::new() };
            match recover(db, &owner, s, &mine(&tasks), &handed, &all) {
                Ok(Some((key, text))) => {
                    facts.keep.insert(key.clone());
                    tell.extend(text.map(|t| (key, t)));
                }
                Ok(None) => {}
                Err(e) => { complete = false; log(format!("cannot write the recovery notice: {e:#}")); }
            }
        }
        match ledger::outbox::sync(db, &owner, &tell, &facts.keep, &facts.retired) {
            Ok(added) => {
                for (_, text) in tell.iter().filter(|(k, _)| added.contains(k)) {
                    log(format!("new: {text}{to}"));
                }
            }
            Err(e) => { complete = false; log(format!("cannot write the outbox: {e:#}")); }
        }
        // A pane that waits: the person is told, once per wait.
        let waits: Vec<&str> = facts.waits.iter().map(|(id, _)| id.as_str()).collect();
        w.notified.retain(|id| waits.contains(&id.as_str()));
        for (id, name) in &facts.waits {
            if w.notified.insert(id.clone()) {
                log(format!("is waiting {} {name}{to}", print::short_id(id)));
                if o.notify {
                    desktop_notify(&format!("{name} ({}) is waiting", print::short_id(id)), "It needs you. Answer it in its pane.");
                }
            }
        }
    }
    // An eligible delivery wins over the deadline on the same step.
    for (owner, s) in &targets {
        let w = ws.get_mut(owner).expect("added above");
        deliver(c, w, db, &reader.file, owner, s, o.notify).await?;
    }
    let owners = ledger::outbox::owners(db)?;
    // A missing Skipper has no registration. Admiral shows the overdue count
    // without receiving the notices or taking ownership of them.
    let mut overdue = HashMap::<String, skiff_core::session::WatchOverdue>::new();
    for owner in &owners {
        let recipient = targets.iter().find(|(o, _)| o == owner).map(|(_, s)| *s);
        if let Err(e) = escalate(o, db, owner, recipient) {
            log(format!("cannot mark notices overdue: {e:#}"));
        }
        if let Some(mut status) = ledger::outbox::overdue(db, owner)? {
            if o.notify {
                status.alert = None;
            }
            let key = if recipient.is_some() { owner.as_str() } else { ledger::GRAND };
            overdue.entry(key.to_owned()).and_modify(|current| {
                current.count += status.count;
                current.alert = current.alert.take().max(status.alert.clone());
            }).or_insert(status);
        }
    }
    for (owner, s) in &targets {
        let w = ws.get_mut(owner).expect("added above");
        w.overdue = overdue.remove(owner);
        w.register(c, &s.id).await?;
    }
    if owners.is_empty() && complete {
        reader.idle = Some((all.clone(), config));
    }
    Ok(None)
}

/// The start of the Skipper `s` of `owner`, done once for each generation
/// of its session. The notices that a Skipper of another generation took
/// and did not act on are queued again. The first step that sees a
/// generation adds its recovery row. When a Skipper of another generation
/// left its mark, this one started again: the row is a notice with the open
/// work, or a row that tells nothing when nothing is open. With no such
/// mark, nothing says that the Skipper started again, so the row tells
/// nothing: a skiffd reload, a handover and an update keep the session, its
/// program and its generation, and only the row is missing (#344). A
/// watcher that starts again finds the row, so it tells nothing twice.
/// Returns the row's key, which stays, and its text as of now while it
/// still waits.
pub(super) fn recover(db: &mut rusqlite::Connection, owner: &str, s: &SessionInfo, tasks: &[ledger::Row], handed: &[ledger::Row], all: &[SessionInfo]) -> Result<Option<(String, Option<String>)>> {
    let Some(gen) = skiff_client::ledger::gen(s) else { return Ok(None) };
    let key = ledger::outbox::recovery_key(gen);
    let seen = ledger::outbox::recovery(db, owner, gen)?;
    if seen.is_none() && !ledger::outbox::earlier_generation(db, owner, gen)? {
        ledger::outbox::add_recovery(db, owner, gen, None)?;
        log(format!("the {owner} Skipper is the first one known here: it did not start again, so it gets no recovery notice"));
        return Ok(Some((key, None)));
    }
    let again = ledger::outbox::requeue(db, owner, gen)?;
    if again > 0 {
        log(format!("the {owner} Skipper started again: {again} delivered notices wait again"));
    }
    if seen == Some(false) {
        return Ok(Some((key, None)));
    }
    let others = ledger::outbox::open_notices(db, owner)?.iter().len().saturating_sub(usize::from(seen == Some(true)));
    let text = recovery_text(tasks, handed, all, others);
    if seen == Some(true) && text.is_none() {
        // Nothing is open any more: the row that waits goes, and the next
        // step leaves the row that tells nothing.
        return Ok(None);
    }
    if seen.is_none() {
        ledger::outbox::add_recovery(db, owner, gen, text.as_deref())?;
        match &text {
            Some(t) => log(format!("new: {t}")),
            None => log(format!("the {owner} Skipper has no open work at its start")),
        }
        return Ok(Some((key, None)));
    }
    Ok(Some((key, text)))
}

/// Report each overdue notice once in the log, status and optional desktop
/// notification. Setting the recipient to Waiting would replace a real wait
/// cause and make the notice fail its own delivery gate.
fn escalate(o: &Options, db: &rusqlite::Connection, owner: &str, s: Option<&SessionInfo>) -> Result<()> {
    // A concurrent inbox read can settle a notice. Select and mark it in the
    // same transaction, and notify only after the mark is durable.
    let tx = db.unchecked_transaction()?;
    let rows = ledger::outbox::to_escalate(&tx, owner, now_ms() as i64)?;
    if rows.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    ledger::outbox::escalated(&tx, &ids)?;
    tx.commit()?;
    let who = match s {
        Some(s) => format!("{} ({})", crate::resolve::display_name(s), print::short_id(&s.id)),
        None => format!("the {owner} Skipper, which has no session"),
    };
    let n = rows.len();
    let cause = if n == 1 { "1 watch notice is not handled".to_string() } else { format!("{n} watch notices are not handled") };
    log(format!("overdue: {cause} by {who}"));
    if o.notify {
        desktop_notify(&format!("{who} needs you"), &format!("{cause}. The first: {}", rows[0].text));
    }
    Ok(())
}

/// Gives each coordinator's watcher the rows it owns, and returns each
/// one's facts, by owner. The grand Skipper alone hears of a hand-off a
/// project Skipper reported; a project or fleet Skipper alone hears that
/// its own hand-off is ready.
#[allow(clippy::too_many_arguments)]
pub(super) fn route(
    ws: &mut Watchers,
    targets: &[(String, &SessionInfo)],
    tasks: &[ledger::Row],
    gone: &[ledger::Row],
    handed: &[ledger::Row],
    plan_rows: &[ledger::Row],
    ready: &[ledger::Ready],
    all: &[SessionInfo],
) -> Vec<(String, Facts)> {
    let coordinators: Vec<&str> = targets.iter().map(|(_, s)| s.id.as_str()).collect();
    let owned = |rows: &[ledger::Row], owner: &str| rows.iter().filter(|r| r.owner == owner).cloned().collect::<Vec<_>>();
    let mut out = Vec::new();
    for (owner, _) in targets {
        let w = ws.entry(owner.clone()).or_default();
        w.after_ledger(Ok(()));
        let grand = owner == ledger::GRAND;
        let handed = if grand { handed } else { &[] };
        let ready: Vec<ledger::Ready> = if grand { Vec::new() } else { ready.iter().filter(|r| r.row.project == *owner).cloned().collect() };
        let facts = w.facts(&owned(tasks, owner), &owned(gone, owner), handed, &owned(plan_rows, owner), &ready, all, &coordinators);
        out.push((owner.clone(), facts));
    }
    out
}

/// Types the rows that wait in `owner`'s outbox into its coordinator
/// `skipper`, as one message, when it can take one. Claim the batch before
/// submitting it so a crash leaves uncertain input available in the inbox.
async fn deliver(c: &Client, w: &mut Watcher, db: &mut rusqlite::Connection, file: &Path, owner: &str, skipper: &SessionInfo, notify: bool) -> Result<()> {
    let rows = match ledger::outbox::waiting(db, owner) {
        Ok(rows) => rows,
        Err(e) => {
            log(format!("cannot read the outbox: {e:#}"));
            return Ok(());
        }
    };
    // A delivered fact that is not processed is due again some time after
    // the Skipper's turn ended.
    let at_rest = skipper.state == SessionState::Idle && !skipper.turn.open;
    if at_rest {
        if let Err(e) = ledger::outbox::schedule(db, owner, skipper.turn.ended_at as i64) {
            log(format!("cannot set the repeat times: {e:#}"));
        }
    }
    let again = ledger::outbox::due(db, owner, now_ms() as i64).unwrap_or_else(|e| {
        log(format!("cannot read the outbox: {e:#}"));
        Vec::new()
    });
    if rows.is_empty() && again.is_empty() {
        w.holds(None, now_ms());
        return Ok(());
    }
    // A row that waits says why, once per reason, and shows in the app
    // when it waits long.
    let hold = hold(skipper, now_ms());
    if let Some(msg) = w.holds(hold.clone(), now_ms()) {
        log(msg);
    }
    if hold.is_some() {
        return Ok(());
    }
    let refs = |rows: &'_ [ledger::outbox::Entry]| -> Vec<(i64, String)> { rows.iter().map(|r| (r.id, r.text.clone())).collect() };
    let (new, old) = (refs(&rows), refs(&again));
    let new: Vec<(i64, &str)> = new.iter().map(|(id, t)| (*id, t.as_str())).collect();
    let old: Vec<(i64, &str)> = old.iter().map(|(id, t)| (*id, t.as_str())).collect();
    let (line, n, m) = message(&new, &old);
    let sent = &rows[..n];
    let repeated = &again[..m];
    if !ledger::outbox::claim(db, owner, sent, repeated, now_ms() as i64)? {
        return Ok(());
    }
    // A child's report: recorded before it goes in, settled after.
    let reports: Vec<String> = sent.iter().filter_map(|r| r.key.as_deref()?.strip_prefix("reported:").map(String::from)).collect();
    let attempts = if reports.is_empty() {
        Vec::new()
    } else {
        ledger::start_reports(file, &reports, &skipper.id, skiff_client::ledger::gen(skipper), &line).unwrap_or_else(|e| {
            log(format!("cannot record the report delivery: {e:#}"));
            Vec::new()
        })
    };
    let ids: Vec<i64> = sent.iter().chain(repeated).map(|r| r.id).collect();
    let d = match submit(c, skipper, &line, notify).await {
        Ok(d) => d,
        Err(e) => {
            if let Err(e) = ledger::end_reports_uncertain(file, &attempts, &format!("{e:#}")) {
                log(format!("cannot record the report delivery: {e:#}"));
            }
            ledger::outbox::settle(db, owner, &ids, skiff_client::ledger::gen(skipper), false)?;
            return Err(e);
        }
    };
    if let Err(e) = ledger::end_reports(file, &attempts, delivery_evidence(d)) {
        log(format!("cannot record the report delivery: {e:#}"));
    }
    // Only a refusal guarantees that nothing entered the pane. Keep
    // uncertain input in the inbox without automatically pasting again.
    if matches!(d, Delivery::Refused) {
        ledger::outbox::release(db, owner, &ids)?;
    } else {
        ledger::outbox::settle(db, owner, &ids, skiff_client::ledger::gen(skipper), matches!(d, Delivery::Taken))?;
    }
    let msg = report(d, &line);
    log(&msg);
    w.after_delivery(d, &msg);
    Ok(())
}

/// A watcher delivery as the ledger records it.
fn delivery_evidence(d: Delivery) -> ledger::Evidence {
    match d {
        Delivery::Taken => ledger::Evidence::TurnStarted,
        Delivery::NoTurn => ledger::Evidence::NoTurn,
        Delivery::Unseen => ledger::Evidence::PasteUnseen(sessions::Miss::NoChange),
        // skiffd typed nothing.
        Delivery::Refused => ledger::Evidence::Refused(9),
    }
}

/// Types `line` into the agent's pane and presses Enter. For an agent
/// Skiff knows, each step is confirmed as `skiff send` confirms it; for
/// any other program, skiffd's gate alone decides. skiffd refuses the
/// message if the person typed after the list this step read, or the
/// agent no longer takes one.
pub(super) async fn submit(c: &Client, skipper: &SessionInfo, line: &str, notify: bool) -> Result<Delivery> {
    let data = sessions::enter_keys(line.as_bytes());
    let code = if sessions::is_agent(skipper) {
        sessions::agent_send(c, skipper, data, line, true, notify).await?
    } else {
        match c.submit_gated(&skipper.id, data, true, true, skipper.input_gen, skiff_core::session::Gate::Ready).await? {
            None => 0,
            Some(_) => 9,
        }
    };
    Ok(match code {
        0 => Delivery::Taken,
        sessions::NO_TURN => Delivery::NoTurn,
        sessions::PASTE_UNSEEN => Delivery::Unseen,
        _ => Delivery::Refused,
    })
}

/// The log text for the first check that holds a watcher message.
pub fn hold(s: &SessionInfo, now: u64) -> Option<String> {
    use skiff_core::watch::{self, Hold};
    Some(match watch::hold(s, watch::recent_input(s, now))? {
        Hold::Working => "it works".into(),
        Hold::Waiting => format!("it waits for the person: {}", s.waiting_cause.as_deref().unwrap_or("no cause")),
        Hold::Exited => "its program exited".into(),
        Hold::OpenTurn => "its turn is open".into(),
        Hold::Foreground => "a shell or an unknown program is in front".into(),
        Hold::Draft => "the person has a draft in its pane".into(),
        Hold::RecentInput => "the person typed in its pane less than 5 s ago".into(),
    })
}

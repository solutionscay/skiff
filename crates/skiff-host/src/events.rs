//! The service's invalidation feed, sent to every connection as
//! `DataChanged`. The config and the ledger are stamped each tick; the
//! worktrees are watched with file-system notifications, so an idle tree
//! costs nothing. A root that cannot be watched is polled instead.
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use skiff_core::config;
use tokio::sync::broadcast;

mod fsevents;
#[cfg(target_os = "linux")]
mod inotify;
mod trees;

use trees::{Changes, Root};

/// How often changes are gathered and sent: at most two events a second.
const TICK: Duration = Duration::from_millis(500);
/// The worktree lists are read again this often, in case `git worktree`
/// ran in a way the watch did not see.
const ROOTS_EVERY: Duration = Duration::from_secs(60);
/// How often a root that cannot be watched is walked.
const POLL_EVERY: Duration = Duration::from_secs(5);
/// With no client for this long, the watches are dropped.
const ALONE_FOR: Duration = Duration::from_secs(60);

/// The service owns one bounded invalidation feed. It deliberately carries
/// no deltas: file-system changes can coalesce, and clients recover every
/// gap by reading the authoritative Host snapshots again.
pub(super) struct DataEvents {
    tx: broadcast::Sender<skiff_host_api::Event>,
}
impl DataEvents {
    pub(super) fn start() -> Self {
        let (tx, _) = broadcast::channel(256);
        let feed = tx.clone();
        std::thread::Builder::new()
            .name("data-events".into())
            .spawn(move || run(feed))
            .expect("start the data-events thread");
        Self { tx }
    }
    pub(super) fn subscribe(&self) -> broadcast::Receiver<skiff_host_api::Event> { self.tx.subscribe() }
}

/// Watches only while a client listens: a service with no client does no
/// file-system work at all.
fn run(tx: broadcast::Sender<skiff_host_api::Event>) {
    let mut feed: Option<Feed> = None;
    let mut alone: Option<Instant> = None;
    let mut sequence = 0u64;
    loop {
        if tx.receiver_count() == 0 {
            let since = *alone.get_or_insert_with(Instant::now);
            if since.elapsed() >= ALONE_FOR { feed = None; }
            std::thread::sleep(TICK);
            continue;
        }
        alone = None;
        let feed = feed.get_or_insert_with(Feed::start);
        if let Some((projects, tasks, worktrees)) = feed.tick() {
            sequence = sequence.wrapping_add(1);
            let _ = tx.send(skiff_host_api::Event::DataChanged { sequence, projects, worktrees, tasks });
        }
    }
}

/// One way to learn that files changed under a set of roots.
trait Watcher {
    /// Starts watching `root`. `false`: it cannot be watched; poll it.
    fn add(&mut self, key: &str, root: &Root) -> bool;
    fn remove(&mut self, key: &str);
    fn flush(&mut self) -> BTreeSet<String> { BTreeSet::new() }
    fn live(&self, _root: &Root) -> bool { true }
    /// Collects changes until `until`.
    fn wait(&mut self, until: Instant, changes: &mut Changes);
}

fn watcher() -> Option<Box<dyn Watcher>> {
    #[cfg(target_os = "linux")]
    let made = inotify::Inotify::new().map(|w| Box::new(w) as Box<dyn Watcher>);
    #[cfg(not(target_os = "linux"))]
    let made = fsevents::FsWatcher::new().map(|w| Box::new(w) as Box<dyn Watcher>);
    match made {
        Ok(w) => Some(w),
        Err(e) => {
            eprintln!("skiff-host: no file-system watch ({e}); worktrees are polled");
            None
        }
    }
}

struct Feed {
    projects: String,
    ledger_path: Option<std::path::PathBuf>,
    ledger: String,
    roots: BTreeMap<String, Root>,
    roots_at: Instant,
    watcher: Option<Box<dyn Watcher>>,
    /// Roots the watcher refused, with their last walk stamp.
    polled: BTreeMap<String, u64>,
    polled_at: Instant,
}

impl Feed {
    /// The first state is the baseline: it reports nothing.
    fn start() -> Self {
        let mut feed = Self {
            projects: config::file_stamp(&config::config_path()),
            ledger_path: ledger_path(),
            ledger: String::new(),
            roots: BTreeMap::new(),
            roots_at: Instant::now(),
            watcher: watcher(),
            polled: BTreeMap::new(),
            polled_at: Instant::now(),
        };
        feed.ledger = feed.ledger_stamp();
        let mut ignored = BTreeSet::new();
        feed.set_roots(trees::roots(), &mut ignored);
        feed
    }

    fn ledger_stamp(&self) -> String {
        self.ledger_path.as_deref().map(skiff_client::ledger::stamp).unwrap_or_default()
    }

    /// Waits one tick, then answers what changed: projects, tasks, worktrees.
    fn tick(&mut self) -> Option<(bool, bool, Vec<String>)> {
        let until = Instant::now() + TICK;
        let mut changes = Changes::default();
        match self.watcher.as_mut() {
            Some(w) => w.wait(until, &mut changes),
            None => std::thread::sleep(until.saturating_duration_since(Instant::now())),
        }
        let mut worktrees = changes.roots;

        let projects = config::file_stamp(&config::config_path());
        let projects_changed = projects != self.projects;
        if projects_changed {
            self.projects = projects;
            self.ledger_path = ledger_path();
        }
        let ledger = self.ledger_stamp();
        let tasks = ledger != self.ledger;
        self.ledger = ledger;

        if changes.all {
            // The watch lost events: every root is new again.
            let keys: Vec<String> = self.roots.keys().cloned().collect();
            self.watcher = watcher();
            let roots = std::mem::take(&mut self.roots);
            self.polled.clear();
            let mut ignored = BTreeSet::new();
            self.set_roots(roots, &mut ignored);
            worktrees.extend(keys);
        }
        if projects_changed || changes.roots_moved || self.roots_at.elapsed() >= ROOTS_EVERY {
            self.set_roots(trees::roots(), &mut worktrees);
        }
        if !self.polled.is_empty() && self.polled_at.elapsed() >= POLL_EVERY {
            self.polled_at = Instant::now();
            for (key, stamp) in self.polled.iter_mut() {
                let next = trees::walk_stamp(&self.roots[key]);
                if next != *stamp {
                    *stamp = next;
                    worktrees.insert(key.clone());
                }
            }
        }
        (projects_changed || tasks || !worktrees.is_empty()).then(|| (projects_changed, tasks, worktrees.into_iter().collect()))
    }

    /// Moves the watch to `next`; added and removed roots go into `changed`.
    fn set_roots(&mut self, next: BTreeMap<String, Root>, changed: &mut BTreeSet<String>) {
        self.roots_at = Instant::now();
        for key in self.roots.keys().filter(|k| !next.contains_key(*k)).cloned().collect::<Vec<_>>() {
            if let Some(w) = self.watcher.as_mut() { w.remove(&key); }
            self.polled.remove(&key);
            self.roots.remove(&key);
            changed.insert(key);
        }
        for (key, root) in next {
            if let Some(old) = self.roots.get(&key) {
                if old == &root && (self.polled.contains_key(&key) || self.watcher.as_ref().is_none_or(|w| w.live(&root))) { continue; }
                if let Some(w) = self.watcher.as_mut() { w.remove(&key); }
                self.polled.remove(&key);
            }
            let watched = self.watcher.as_mut().is_some_and(|w| w.add(&key, &root));
            if !watched { self.polled.insert(key.clone(), trees::walk_stamp(&root)); }
            self.roots.insert(key.clone(), root);
            changed.insert(key);
        }
        if let Some(w) = &mut self.watcher {
            for key in w.flush() {
                w.remove(&key);
                self.polled.insert(key.clone(), trees::walk_stamp(&self.roots[&key]));
            }
        }
    }
}

fn ledger_path() -> Option<std::path::PathBuf> {
    skiff_client::ledger::path().ok()
}

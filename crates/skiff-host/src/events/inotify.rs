//! Linux: one inotify watch per folder a root covers, plus its Git folder.
//! The mask leaves out opens and reads, so `git status` and file reads in a
//! worktree make no events.
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::os::fd::{AsFd, AsRawFd};
use std::path::{Path, PathBuf};
use std::time::Instant;

use inotify::{EventMask, WatchDescriptor, WatchMask};

use super::trees::{self, Changes, Root};
use super::Watcher;

fn mask() -> WatchMask {
    WatchMask::CREATE
        | WatchMask::DELETE
        | WatchMask::MODIFY
        | WatchMask::CLOSE_WRITE
        | WatchMask::ATTRIB
        | WatchMask::MOVED_FROM
        | WatchMask::MOVED_TO
        | WatchMask::ONLYDIR
        | WatchMask::DONT_FOLLOW
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A folder of the worktree's files.
    Tree,
    /// A Git folder: its `index` and `HEAD` count.
    Git,
    /// A repository's `worktrees` folder: a change moves the roots.
    GitWorktrees,
    Refs,
    Branches,
}

struct Dir {
    path: PathBuf,
    kind: Kind,
    /// The roots this folder belongs to.
    owners: BTreeSet<String>,
}

pub(super) struct Inotify {
    fd: inotify::Inotify,
    dirs: HashMap<WatchDescriptor, Dir>,
    by_path: HashMap<PathBuf, WatchDescriptor>,
    gitdirs: HashMap<String, PathBuf>,
    rules: HashMap<String, trees::Ignore>,
    buf: Vec<u8>,
}

impl Inotify {
    pub(super) fn new() -> std::io::Result<Self> {
        Ok(Self { fd: inotify::Inotify::init()?, dirs: HashMap::new(), by_path: HashMap::new(), gitdirs: HashMap::new(), rules: HashMap::new(), buf: vec![0; 64 * 1024] })
    }

    /// Adds `owner` to the watch on `path`. A missing folder is no error.
    fn watch(&mut self, path: &Path, kind: Kind, owner: &str) -> std::io::Result<()> {
        if let Some(wd) = self.by_path.get(path) {
            if let Some(d) = self.dirs.get_mut(wd) { d.owners.insert(owner.to_owned()); }
            return Ok(());
        }
        match self.fd.watches().add(path, mask()) {
            Ok(wd) => {
                // The kernel answers the same descriptor for one folder seen
                // through two paths; the first path stays.
                let d = self.dirs.entry(wd.clone()).or_insert_with(|| Dir { path: path.to_path_buf(), kind, owners: BTreeSet::new() });
                d.owners.insert(owner.to_owned());
                self.by_path.insert(path.to_path_buf(), wd);
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ENOTDIR) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn watch_tree(&mut self, top: &Path, owners: &BTreeSet<String>) -> std::io::Result<()> {
        for dir in trees::tree_dirs(top) {
            for owner in owners { self.watch(&dir, Kind::Tree, owner)?; }
        }
        Ok(())
    }

    fn watch_branches(&mut self, path: &Path, owners: &BTreeSet<String>) -> std::io::Result<()> {
        if !path.is_dir() { return Ok(()); }
        for entry in walkdir::WalkDir::new(path) {
            let entry = entry?;
            if entry.file_type().is_dir() {
                for owner in owners { self.watch(entry.path(), Kind::Branches, owner)?; }
            }
        }
        Ok(())
    }

    fn watch_refs(&mut self, refs: &Path, owners: &BTreeSet<String>) -> std::io::Result<()> {
        for owner in owners { self.watch(refs, Kind::Refs, owner)?; }
        for name in ["heads", "remotes"] { self.watch_branches(&refs.join(name), owners)?; }
        Ok(())
    }

    fn forget(&mut self, wd: &WatchDescriptor) {
        if let Some(d) = self.dirs.remove(wd) {
            if self.by_path.get(&d.path) == Some(wd) { self.by_path.remove(&d.path); }
        }
    }

    /// Stops watching `path` and every folder under it.
    fn drop_under(&mut self, path: &Path) {
        let gone: Vec<WatchDescriptor> = self.dirs.iter().filter(|(_, d)| d.path.starts_with(path)).map(|(wd, _)| wd.clone()).collect();
        for wd in gone {
            let _ = self.fd.watches().remove(wd.clone());
            self.forget(&wd);
        }
    }

    fn event(&mut self, wd: &WatchDescriptor, mask: EventMask, name: Option<&OsStr>, changes: &mut Changes) {
        if mask.contains(EventMask::Q_OVERFLOW) {
            changes.all = true;
            return;
        }
        if mask.contains(EventMask::IGNORED) {
            if self.dirs.get(wd).is_some_and(|d| d.owners.iter().any(|key| Path::new(key) == d.path)) { changes.roots_moved = true; }
            self.forget(wd);
            return;
        }
        let Some(d) = self.dirs.get(wd) else { return };
        let (kind, path, owners) = (d.kind, d.path.clone(), d.owners.clone());
        let Some(name) = name else { return };
        match kind {
            Kind::Git => {
                if trees::git_state(name) {
                    changes.roots.extend(owners.into_iter().filter(|k| self.gitdirs.get(k) == Some(&path)));
                } else if name == "packed-refs" {
                    changes.roots.extend(owners);
                } else if name == "refs" {
                    if self.watch_refs(&path.join(name), &owners).is_err() { changes.all = true; }
                    changes.roots.extend(owners);
                } else if name == "worktrees" && mask.contains(EventMask::ISDIR) {
                    changes.roots_moved = true;
                    if mask.intersects(EventMask::CREATE | EventMask::MOVED_TO) {
                        for owner in &owners { let _ = self.watch(&path.join(name), Kind::GitWorktrees, owner); }
                    }
                }
            }
            Kind::GitWorktrees => changes.roots_moved = true,
            Kind::Refs | Kind::Branches => {
                if kind == Kind::Refs && name != "heads" && name != "remotes" { return; }
                if mask.contains(EventMask::ISDIR) {
                    let dir = path.join(name);
                    if mask.intersects(EventMask::DELETE | EventMask::MOVED_FROM) {
                        self.drop_under(&dir);
                    } else if mask.intersects(EventMask::CREATE | EventMask::MOVED_TO)
                        && self.watch_branches(&dir, &owners).is_err() { changes.all = true; }
                }
                changes.roots.extend(owners);
            }
            Kind::Tree => {
                if name == ".git" {
                    changes.roots_moved = true;
                    return;
                }
                if trees::skipped(name) { return; }
                let full = path.join(name);
                let owners: BTreeSet<_> = owners.into_iter().filter(|key|
                    self.rules.get_mut(key).is_none_or(|rules| !rules.ignored(&full, mask.contains(EventMask::ISDIR)))
                ).collect();
                if owners.is_empty() { return; }
                if mask.contains(EventMask::ISDIR) {
                    if mask.intersects(EventMask::DELETE | EventMask::MOVED_FROM) {
                        self.drop_under(&full);
                    } else if mask.intersects(EventMask::CREATE | EventMask::MOVED_TO) {
                        if !trees::tree_dir(&path, name) { return; }
                        if self.watch_tree(&full, &owners).is_err() { changes.all = true; }
                    }
                }
                changes.roots.extend(owners);
            }
        }
    }
}

impl Watcher for Inotify {
    fn live(&self, root: &Root) -> bool { self.by_path.contains_key(&root.path) }

    fn add(&mut self, key: &str, root: &Root) -> bool {
        self.rules.insert(key.to_owned(), trees::Ignore::new(root));
        let owners = BTreeSet::from([key.to_owned()]);
        let mut ok = self.watch_tree(&root.path, &owners).is_ok();
        if ok {
            if let Some(g) = &root.gitdir {
                self.gitdirs.insert(key.to_owned(), g.clone());
                ok = self.watch(g, Kind::Git, key).is_ok();
            }
            if let Some(g) = &root.common {
                ok = ok && self.watch(g, Kind::Git, key).is_ok()
                    && self.watch(&g.join("worktrees"), Kind::GitWorktrees, key).is_ok()
                    && self.watch_refs(&g.join("refs"), &owners).is_ok();
            }
        }
        if !ok {
            // Most likely the watch limit: this root is polled instead.
            self.remove(key);
            eprintln!("skiff-host: cannot watch {}; it is polled", root.path.display());
        }
        ok
    }

    fn remove(&mut self, key: &str) {
        self.gitdirs.remove(key);
        self.rules.remove(key);
        let mut gone = Vec::new();
        for (wd, d) in self.dirs.iter_mut() {
            if d.owners.remove(key) && d.owners.is_empty() { gone.push(wd.clone()); }
        }
        for wd in gone {
            let _ = self.fd.watches().remove(wd.clone());
            self.forget(&wd);
        }
    }

    fn wait(&mut self, until: Instant, changes: &mut Changes) {
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { return; }
            let mut pfd = libc::pollfd { fd: self.fd.as_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let ms = left.as_millis().clamp(1, i32::MAX as u128) as i32;
            // SAFETY: one valid pollfd for the inotify descriptor this value owns.
            if unsafe { libc::poll(&mut pfd, 1, ms) } <= 0 { continue; }
            let mut buf = std::mem::take(&mut self.buf);
            let events: Vec<(WatchDescriptor, EventMask, Option<std::ffi::OsString>)> = match self.fd.read_events(&mut buf) {
                Ok(events) => events.map(|e| (e.wd, e.mask, e.name.map(OsStr::to_os_string))).collect(),
                Err(_) => Vec::new(),
            };
            self.buf = buf;
            for (wd, mask, name) in events {
                self.event(&wd, mask, name.as_deref(), changes);
            }
        }
    }
}

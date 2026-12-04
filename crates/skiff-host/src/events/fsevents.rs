//! macOS and other systems: notify's native watcher (FSEvents on macOS),
//! one recursive watch per root and one plain watch on its Git folder.
//! FSEvents reports no reads, so `git status` makes no events. Linux uses
//! the inotify watcher instead, but this one builds there too, so it is
//! type-checked on every build.
#![cfg_attr(target_os = "linux", allow(dead_code))]
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;

use notify::{EventKind, RecursiveMode, Watcher as _};

use super::trees::{self, Changes, Root};
use super::Watcher;

pub(super) struct FsWatcher {
    watcher: notify::RecommendedWatcher,
    paths: BTreeSet<PathBuf>,
    rx: mpsc::Receiver<notify::Result<notify::Event>>,
    roots: BTreeMap<String, (Root, trees::Ignore)>,
}

impl FsWatcher {
    pub(super) fn new() -> notify::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let watcher = notify::recommended_watcher(move |e| { let _ = tx.send(e); })?;
        Ok(Self { watcher, paths: BTreeSet::new(), rx, roots: BTreeMap::new() })
    }

    fn path(&mut self, path: &Path, is_dir: bool, changes: &mut Changes) {
        for (key, (root, rules)) in &mut self.roots {
            if let Some(g) = &root.gitdir {
                if path.parent() == Some(g.as_path()) {
                    if path.file_name().is_some_and(trees::git_state) { changes.roots.insert(key.clone()); }
                    continue;
                }
                if path.parent() == Some(g.join("worktrees").as_path()) {
                    changes.roots_moved = true;
                    continue;
                }
            }
            let Ok(rel) = path.strip_prefix(&root.path) else { continue };
            if rel.components().any(|c| trees::skipped(c.as_os_str())) || rules.ignored(path, is_dir) { continue; }
            changes.roots.insert(key.clone());
        }
    }
}

impl Watcher for FsWatcher {
    fn add(&mut self, key: &str, root: &Root) -> bool {
        if !root.path.is_dir() { return false; }
        self.roots.insert(key.to_owned(), (root.clone(), trees::Ignore::new(root)));
        true
    }

    fn remove(&mut self, key: &str) {
        self.roots.remove(key);
    }

    fn flush(&mut self) -> BTreeSet<String> {
        let mut next = BTreeSet::new();
        for (root, _) in self.roots.values() {
            next.insert(root.path.clone());
            if let Some(git) = root.gitdir.as_ref().filter(|g| !g.starts_with(&root.path)) {
                next.insert(git.clone());
            }
        }
        if next == self.paths { return BTreeSet::new(); }
        let mut batch = self.watcher.paths_mut();
        for path in self.paths.difference(&next) { let _ = batch.remove(path); }
        let mut failed = BTreeSet::new();
        for path in next.difference(&self.paths) {
            if batch.add(path, RecursiveMode::Recursive).is_err() { failed.insert(path.clone()); }
        }
        let committed = batch.commit().is_ok();
        next.retain(|p| !failed.contains(p));
        self.paths = next;
        self.roots.iter().filter(|(_, (r, _))| !committed || failed.contains(&r.path)
            || r.gitdir.as_ref().is_some_and(|p| failed.contains(p))).map(|(key, _)| key.clone()).collect()
    }

    fn wait(&mut self, until: Instant, changes: &mut Changes) {
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { return; }
            let event = match self.rx.recv_timeout(left) {
                Ok(Ok(e)) => e,
                Ok(Err(_)) => { changes.all = true; continue; }
                Err(mpsc::RecvTimeoutError::Timeout) => return,
                Err(mpsc::RecvTimeoutError::Disconnected) => { std::thread::sleep(left); return; }
            };
            if event.need_rescan() {
                changes.all = true;
                continue;
            }
            if matches!(event.kind, EventKind::Access(_)) { continue; }
            for path in &event.paths { self.path(path, path.is_dir() || matches!(event.kind, EventKind::Remove(notify::event::RemoveKind::Folder)), changes); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_index_changes_only_its_worktree() {
        let mut feed = FsWatcher::new().unwrap();
        let main = std::env::current_dir().unwrap();
        let git = main.join(".git");
        let admin = git.join("worktrees/linked");
        let linked = main.with_file_name("linked");
        for (path, gitdir) in [(main.clone(), git.clone()), (linked.clone(), admin.clone())] {
            let root = Root { path: path.clone(), gitdir: Some(gitdir), common: Some(git.clone()) };
            feed.roots.insert(path.display().to_string(), (root.clone(), trees::Ignore::new(&root)));
        }
        let mut changes = Changes::default();
        feed.path(&admin.join("index"), false, &mut changes);
        assert!(!changes.roots_moved);
        assert_eq!(changes.roots, BTreeSet::from([linked.display().to_string()]));
        feed.path(&admin, true, &mut changes);
        assert!(changes.roots_moved);
    }
}

//! macOS and other systems: notify's native watcher (FSEvents on macOS),
//! one recursive watch per root and one plain watch on its Git folder.
//! FSEvents reports no reads, so `git status` makes no events. Linux uses
//! the inotify watcher instead, but this one builds there too, so it is
//! type-checked on every build.
#![cfg_attr(target_os = "linux", allow(dead_code))]
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc;
use std::time::Instant;

use notify::{EventKind, RecursiveMode, Watcher as _};

use super::trees::{self, Changes, Root};
use super::Watcher;

pub(super) struct FsWatcher {
    watcher: notify::RecommendedWatcher,
    rx: mpsc::Receiver<notify::Result<notify::Event>>,
    roots: BTreeMap<String, (Root, trees::Ignore)>,
}

impl FsWatcher {
    pub(super) fn new() -> notify::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let watcher = notify::recommended_watcher(move |e| { let _ = tx.send(e); })?;
        Ok(Self { watcher, rx, roots: BTreeMap::new() })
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
        if self.watcher.watch(&root.path, RecursiveMode::Recursive).is_err() {
            return false;
        }
        if let Some(g) = root.gitdir.as_ref().filter(|g| !g.starts_with(&root.path)) {
            let _ = self.watcher.watch(g, RecursiveMode::Recursive);
        }
        self.roots.insert(key.to_owned(), (root.clone(), trees::Ignore::new(root)));
        true
    }

    fn remove(&mut self, key: &str) {
        let Some((root, _)) = self.roots.remove(key) else { return };
        let shared = |p: &Path| self.roots.values().any(|(r, _)| r.path == p || r.gitdir.as_deref() == Some(p));
        if !shared(&root.path) { let _ = self.watcher.unwatch(&root.path); }
        if let Some(g) = root.gitdir.as_ref().filter(|g| !g.starts_with(&root.path) && !shared(g)) {
            let _ = self.watcher.unwatch(g);
        }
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

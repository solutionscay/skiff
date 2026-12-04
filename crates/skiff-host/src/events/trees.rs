//! The roots the feed watches: each open project's folder and its
//! worktrees, with the Git folder that holds each one's index and HEAD.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use skiff_core::{config, git};

use crate::folders::SKIP;

/// One watched worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Root {
    pub path: PathBuf,
    /// Where its `index` and `HEAD` live: `.git` for a main checkout, the
    /// folder its `.git` file names for a linked worktree.
    pub gitdir: Option<PathBuf>,
}

/// What a watcher saw during one wait.
#[derive(Default)]
pub(super) struct Changes {
    /// Roots whose files, index or HEAD changed.
    pub roots: BTreeSet<String>,
    /// A worktree was added or removed: read the worktree lists again.
    pub roots_moved: bool,
    /// Events were lost: treat every root as changed and watch it again.
    pub all: bool,
}

/// Each open project's folder and worktrees, by path. One `git worktree
/// list` per project; called when the config changes, a repository's
/// worktree list changes, or once a minute.
pub(super) fn roots() -> BTreeMap<String, Root> {
    let mut out = BTreeMap::new();
    let Ok(cfg) = config::load() else { return out };
    for project in cfg.projects.into_iter().filter(|p| !p.closed) {
        let mut paths = BTreeSet::new();
        if project.path.is_dir() {
            if let Ok(worktrees) = git::list_worktrees(&project.path) {
                paths.extend(worktrees.into_iter().map(|w| w.path));
            }
        }
        paths.insert(project.path);
        for path in paths {
            let gitdir = gitdir(&path);
            out.insert(path.to_string_lossy().into_owned(), Root { path, gitdir });
        }
    }
    out
}

/// The folder that holds `root`'s index: its `.git` folder, or the one its
/// `.git` file points at.
fn gitdir(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let named = PathBuf::from(text.strip_prefix("gitdir:")?.trim());
    let dir = if named.is_absolute() { named } else { root.join(named) };
    dir.is_dir().then_some(dir)
}

/// A name the feed never looks inside: Git's own folder and built or
/// fetched files.
pub(super) fn skipped(name: &std::ffi::OsStr) -> bool {
    name == ".git" || name.to_str().is_some_and(|n| SKIP.contains(&n))
}

/// A file Git changes when the index or the checked-out branch changes.
pub(super) fn git_state(name: &std::ffi::OsStr) -> bool {
    name == "index" || name == "HEAD"
}

/// The folders under `root` a watch covers: not ignored by Git, not in
/// [`SKIP`], not `.git`. Hidden folders count.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn tree_dirs(root: &Path) -> impl Iterator<Item = PathBuf> {
    walker(root).build().flatten().filter(|e| e.file_type().is_some_and(|t| t.is_dir())).map(|e| e.into_path())
}

/// Whether the folder `name` in `parent` is one [`tree_dirs`] would list.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn tree_dir(parent: &Path, name: &std::ffi::OsStr) -> bool {
    walker(parent).max_depth(Some(1)).build().flatten().any(|e| e.depth() == 1 && e.file_name() == name && e.file_type().is_some_and(|t| t.is_dir()))
}

fn walker(root: &Path) -> ignore::WalkBuilder {
    let mut b = ignore::WalkBuilder::new(root);
    b.hidden(false).follow_links(false).filter_entry(|e| !skipped(e.file_name()));
    b
}

/// A cheap-enough change stamp for a root the watch cannot cover: length,
/// mtime and path of each entry, plus the index. Not a content hash.
pub(super) fn walk_stamp(root: &Root) -> u64 {
    let mut stamp = 0xcbf29ce484222325u64;
    let mut mix = |n: u64| { stamp ^= n; stamp = stamp.wrapping_mul(0x100000001b3); };
    let nanos = |m: &std::fs::Metadata| m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0);
    for entry in walkdir::WalkDir::new(&root.path).into_iter().filter_entry(|e| e.depth() == 0 || !skipped(e.file_name())).flatten() {
        if let Ok(meta) = entry.metadata() {
            mix(meta.len());
            mix(nanos(&meta));
            for b in entry.path().as_os_str().as_encoded_bytes() { mix(u64::from(*b)); }
        }
    }
    for name in ["index", "HEAD"] {
        if let Some(meta) = root.gitdir.as_ref().and_then(|g| std::fs::metadata(g.join(name)).ok()) {
            mix(meta.len());
            mix(nanos(&meta));
        }
    }
    stamp
}

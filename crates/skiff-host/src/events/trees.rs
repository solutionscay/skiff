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
    pub common: Option<PathBuf>,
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
            let common = gitdir.as_ref().map(|dir| std::fs::read_to_string(dir.join("commondir")).ok()
                .and_then(|s| dir.join(s.trim()).canonicalize().ok()).unwrap_or_else(|| dir.clone()));
            out.insert(path.to_string_lossy().into_owned(), Root { path, gitdir, common });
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

/// Compiled Git rules for one worktree. Load each folder's rules on first use.
pub(super) struct Ignore {
    root: PathBuf,
    folders: BTreeMap<PathBuf, ignore::gitignore::Gitignore>,
    exclude: ignore::gitignore::Gitignore,
    global: ignore::gitignore::Gitignore,
}

impl Ignore {
    pub fn new(root: &Root) -> Self {
        use ignore::gitignore::GitignoreBuilder;
        let mut exclude = GitignoreBuilder::new(&root.path);
        if let Some(common) = &root.common {
            exclude.add(common.join("info/exclude"));
        }
        Self {
            root: root.path.clone(),
            folders: BTreeMap::new(),
            exclude: exclude.build().unwrap_or_else(|_| ignore::gitignore::Gitignore::empty()),
            global: GitignoreBuilder::new(&root.path).build_global().0,
        }
    }

    pub fn ignored(&mut self, path: &Path, is_dir: bool) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else { return false };
        if path.file_name().is_some_and(|n| n == ".gitignore") {
            if let Some(dir) = path.parent() { self.folders.remove(dir); }
        }
        if is_dir { self.folders.retain(|dir, _| !dir.starts_with(path)); }
        let mut parent = self.root.clone();
        for part in rel.components() {
            let child = parent.join(part);
            let directory = child != path || is_dir;
            self.folders.entry(parent.clone()).or_insert_with(|| {
                let mut builder = ignore::gitignore::GitignoreBuilder::new(&parent);
                builder.add(parent.join(".gitignore"));
                builder.build().unwrap_or_else(|_| ignore::gitignore::Gitignore::empty())
            });
            let ignored = parent.ancestors().take_while(|dir| dir.starts_with(&self.root))
                .filter_map(|dir| self.folders.get(dir)).chain([&self.exclude, &self.global])
                .map(|rules| rules.matched(&child, directory)).find(|m| !m.is_none());
            if ignored.is_some_and(|m| m.is_ignore()) { return true; }
            parent = child;
        }
        false
    }
}

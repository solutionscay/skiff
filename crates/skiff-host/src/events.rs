//! The service's invalidation feed: a poll of the config, the ledger and the
//! worktrees, sent to every connection as `DataChanged`.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use skiff_core::{config, project};
use tokio::sync::broadcast;

/// The service owns one bounded invalidation feed. It deliberately carries
/// no deltas: file-system changes can coalesce, and clients recover every
/// gap by reading the authoritative Host snapshots again.
pub(super) struct DataEvents {
    tx: broadcast::Sender<skiff_host_api::Event>,
}
impl DataEvents {
    pub(super) fn start() -> Self {
        let (tx, _) = broadcast::channel(256);
        let watch = tx.clone();
        tokio::spawn(async move {
            let mut previous = tokio::task::spawn_blocking(data_snapshot).await.unwrap_or_default();
            let mut sequence = 0u64;
            let mut rest = POLL;
            loop {
                tokio::time::sleep(rest).await;
                let started = std::time::Instant::now();
                let next = tokio::task::spawn_blocking(data_snapshot).await.unwrap_or_default();
                rest = rest_after(started.elapsed());
                let projects = next.projects != previous.projects;
                let ledger = next.ledger != previous.ledger;
                let worktrees = next.worktrees.iter().filter_map(|(path, stamp)| {
                    (previous.worktrees.get(path) != Some(stamp)).then(|| path.clone())
                }).chain(previous.worktrees.keys().filter(|path| !next.worktrees.contains_key(*path)).cloned()).collect::<Vec<_>>();
                if projects || ledger || !worktrees.is_empty() {
                    sequence = sequence.wrapping_add(1);
                    let _ = watch.send(skiff_host_api::Event::DataChanged { sequence, projects, worktrees, tasks: ledger });
                }
                previous = next;
            }
        });
        Self { tx }
    }
    pub(super) fn subscribe(&self) -> broadcast::Receiver<skiff_host_api::Event> { self.tx.subscribe() }
}

/// The shortest time between two polls.
const POLL: Duration = Duration::from_millis(500);

/// The time to wait after a poll that took `scan`: nine times as long, and
/// [`POLL`] at least. So the feed uses at most a tenth of one core, however
/// many files the worktrees hold; with large trees it reports later instead.
fn rest_after(scan: Duration) -> Duration {
    (scan * 9).max(POLL)
}

#[derive(Default)]
struct DataSnapshot { projects: String, ledger: String, worktrees: BTreeMap<String, u64> }

/// A cheap-enough invalidation stamp, not a content hash. A write that keeps
/// mtimes is outside normal filesystem semantics; a reconnect snapshot still
/// makes that harmless.
fn data_snapshot() -> DataSnapshot {
    let projects = config::file_stamp(&config::config_path());
    let ledger = skiff_client::ledger::path().ok().map(|p| skiff_client::ledger::stamp(&p)).unwrap_or_default();
    let mut worktrees = BTreeMap::new();
    if let Ok(rows) = project::list() {
        for project in rows.into_iter().filter(|p| !p.closed) {
            let mut paths = BTreeSet::new();
            paths.insert(project.path);
            for wt in project.worktrees { paths.insert(wt.path); }
            for path in paths {
                let stamp = tree_stamp(&path);
                worktrees.insert(path.to_string_lossy().into_owned(), stamp);
            }
        }
    }
    DataSnapshot { projects, ledger, worktrees }
}

/// The stamp of one worktree: the size, the time and the path of each file.
/// The walk leaves out what git ignores (`.gitignore`, `.git/info/exclude`,
/// the user's excludes file): `node_modules`, `target` and other build
/// output hold most of the files of a tree, and none of them is a change.
/// `.git` is left out too, except for its index, so a staged Git-only edit
/// also invalidates its worktree.
fn tree_stamp(path: &Path) -> u64 {
    let mut stamp = 0xcbf29ce484222325u64;
    // `parents(false)`: the rules of a folder above the worktree are those of
    // another repository. `require_git(false)`: a project in a folder of a
    // repository, or with no git, still keeps to its `.gitignore` files.
    let walk = ignore::WalkBuilder::new(path)
        .hidden(false)
        .ignore(false)
        .parents(false)
        .require_git(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    for entry in walk.flatten() {
        if let Ok(meta) = entry.metadata() {
            for n in [meta.len(), modified(&meta)] {
                stamp ^= n; stamp = stamp.wrapping_mul(0x100000001b3);
            }
            for b in entry.path().as_os_str().as_encoded_bytes() { stamp ^= u64::from(*b); stamp = stamp.wrapping_mul(0x100000001b3); }
        }
    }
    if let Ok(meta) = std::fs::metadata(path.join(".git/index")) {
        for n in [meta.len(), modified(&meta)] {
            stamp ^= n; stamp = stamp.wrapping_mul(0x100000001b3);
        }
    }
    stamp
}

fn modified(meta: &std::fs::Metadata) -> u64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The feed polled every worktree file by file, build output included,
    /// and used a whole core. A file git ignores is not part of the stamp; a
    /// file git sees is. A slow poll rests in proportion.
    #[test]
    fn the_stamp_leaves_out_what_git_ignores_and_a_slow_poll_rests() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("skiff-feed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join(".gitignore"), "node_modules/\n").unwrap();
        fs::write(dir.join("src/main.rs"), "fn main() {}").unwrap();
        let before = tree_stamp(&dir);

        fs::write(dir.join("node_modules/pkg/index.js"), "built").unwrap();
        assert_eq!(tree_stamp(&dir), before, "an ignored file changed the stamp");

        fs::write(dir.join("src/lib.rs"), "pub fn f() {}").unwrap();
        assert_ne!(tree_stamp(&dir), before, "a new source file left the stamp as it was");
        fs::remove_dir_all(&dir).unwrap();

        assert_eq!(rest_after(Duration::from_millis(10)), POLL);
        assert_eq!(rest_after(Duration::from_secs(1)), Duration::from_secs(9));
    }
}

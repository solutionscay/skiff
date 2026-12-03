//! A full disk under the ledger (#325): `skiff ledger` says so in one plain
//! sentence and exits 13, the command leaves nothing behind, and the next
//! command works with no repair. A debug build's page limit gives SQLite's
//! `SQLITE_FULL` on a disk that has room.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const SKIFF: &str = env!("CARGO_BIN_EXE_skiff");

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("skiff-ledger-full-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// `skiff ledger ARGS` against a private ledger, config and home, and a
/// socket where no daemon runs. `pages` is the debug build's page limit.
fn ledger(d: &Path, args: &[&str], pages: Option<u32>) -> Output {
    let mut cmd = Command::new(SKIFF);
    cmd.args(["--socket", &d.join("none.sock").display().to_string(), "ledger", "--person"])
        .args(args)
        .env("SKIFF_LEDGER", d.join("ledger.db"))
        .env("SKIFF_CONFIG", d.join("projects.toml"))
        .env("HOME", d)
        .env("XDG_CONFIG_HOME", d.join("xdg"))
        .env_remove("SKIFF_SESSION")
        .env_remove("SKIFF_TEST_LEDGER_PAGES")
        .stdin(Stdio::null());
    if let Some(n) = pages {
        cmd.env("SKIFF_TEST_LEDGER_PAGES", n.to_string());
    }
    cmd.output().unwrap()
}

fn uids(d: &Path) -> Vec<String> {
    let out = ledger(d, &["ls", "--json"], None);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v.as_array().unwrap().iter().map(|r| r["uid"].as_str().unwrap().to_string()).collect()
}

/// How many rows the ledger's journal has.
fn journal_rows(d: &Path) -> i64 {
    let db = rusqlite::Connection::open_with_flags(d.join("ledger.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    db.query_row("SELECT count(*) FROM journal", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_full_ledger_exits_13_in_plain_words_and_leaves_nothing_behind() {
    let d = scratch("add");
    let first = ledger(&d.0, &["add", "--plan", "--task", "the first plan"], None);
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let before = uids(&d.0);
    assert_eq!(before.len(), 1);

    // No page beyond the file's size: a task this long needs new ones.
    let long = "x".repeat(64 * 1024);
    let full = ledger(&d.0, &["add", "--plan", "--task", &long], Some(1));
    let err = String::from_utf8_lossy(&full.stderr);
    assert_eq!(full.status.code(), Some(13), "{err}");
    assert!(err.contains("skiff: the disk that holds") && err.contains("ledger.db is full: "), "{err}");
    assert!(!err.contains("disk I/O error") && !err.contains("database or disk is full"), "{err}");
    assert!(full.stdout.is_empty(), "a failed add prints no row");

    // No row and no journal row, and the next command works with no repair.
    assert_eq!(uids(&d.0), before);
    assert_eq!(journal_rows(&d.0), 1, "the journal has the first plan only");
    let next = ledger(&d.0, &["add", "--plan", "--task", "the second plan"], None);
    assert!(next.status.success(), "{}", String::from_utf8_lossy(&next.stderr));
    assert_eq!(uids(&d.0).len(), 2);
}

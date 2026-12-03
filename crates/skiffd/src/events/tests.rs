use super::db::{Db, OpenError, Row};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("skiff-events-unit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("events.db")
}

fn row(id: &str) -> Row {
    Row { id: id.into(), ..Row::new(1, "turn.ended", json!({})) }
}

/// The rule of #325's cause B: the WAL's index is never a mapped file. On a
/// full disk a mapped index ends the process with SIGBUS.
#[test]
fn the_log_maps_no_shm_file() {
    let path = scratch("shm");
    let mut db = Db::open(&path).unwrap();
    db.commit(&[row("a")], &[], &[], 1, || ()).unwrap();
    assert!(std::path::Path::new(&format!("{}-wal", path.display())).exists());
    assert!(!std::path::Path::new(&format!("{}-shm", path.display())).exists());
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}

/// A number names one committed event: a repeat of an id adds nothing, and
/// after a prune and a new open the next number follows the last one given.
#[test]
fn numbers_follow_the_last_committed_one() {
    let path = scratch("seq");
    let mut db = Db::open(&path).unwrap();
    assert_eq!(db.commit(&[row("a"), row("b"), row("a")], &[], &[], 1, || ()).unwrap(), 2);
    let log = db.log.clone();
    assert_eq!(db.prune(u64::MAX).unwrap(), 2);
    db.close();
    let mut db = Db::open(&path).unwrap();
    assert!(db.was_clean);
    assert_eq!((db.log.clone(), db.head, db.oldest()), (log, 2, 0));
    assert_eq!(db.commit(&[row("c")], &[], &[], 1, || ()).unwrap(), 3);
    assert_eq!(db.read(0, 10, &[]).unwrap().iter().map(|e| (e.seq, e.id.clone())).collect::<Vec<_>>(), [(3, "c".to_string())]);
    // No clean close: the next open says so.
    drop(db);
    assert!(!Db::open(&path).unwrap().was_clean);
}

/// A file of a newer skiffd keeps every byte. A file that is not a
/// database is proved damaged, not taken for one that cannot be opened.
#[test]
fn a_newer_file_is_left_alone_and_a_damaged_one_is_proved() {
    let path = scratch("newer");
    Db::open(&path).unwrap().close();
    rusqlite::Connection::open(&path).unwrap().execute_batch("PRAGMA user_version = 99;").unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(Db::open(&path), Err(OpenError::Newer(99))));
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let path = scratch("damaged");
    std::fs::write(&path, [7u8; 4096]).unwrap();
    assert!(matches!(Db::open(&path), Err(OpenError::Damaged(_))));
    let path = scratch("damaged-pages");
    let mut db = Db::open(&path).unwrap();
    db.commit(&(0..200).map(|i| row(&i.to_string())).collect::<Vec<_>>(), &[], &[], 1, || ()).unwrap();
    db.close();
    let mut bytes = std::fs::read(&path).unwrap();
    for b in bytes.iter_mut().skip(4096).take(8192) {
        *b = 0xA5;
    }
    std::fs::write(&path, bytes).unwrap();
    assert!(matches!(Db::open(&path), Err(OpenError::Damaged(_))));
}

/// #325: a file that cannot grow gives `SQLITE_FULL`, which is the full
/// disk. The commit that fails leaves no part of its batch, and the next
/// commit works when the file can grow again.
#[test]
fn a_commit_that_gets_sqlite_full_is_the_full_disk_and_leaves_no_part() {
    let path = scratch("full");
    let mut db = Db::open(&path).unwrap();
    assert_eq!(db.commit(&[row("a")], &[], &[], 1, || ()).unwrap(), 1);
    db.no_more_pages();
    let many: Vec<Row> = (0..400).map(|i| row(&format!("b{i}"))).collect();
    let e = db.commit(&many, &[("sub".to_string(), 1)], &[], 2, || ()).unwrap_err();
    assert!(super::db::is_full(&e), "{e}");
    assert_eq!((db.head, db.read(0, 500, &[]).unwrap().len(), db.cursors().len()), (1, 1, 0));
    drop(db);
    let mut db = Db::open(&path).unwrap();
    assert_eq!(db.commit(&many, &[], &[], 3, || ()).unwrap(), 401);
}

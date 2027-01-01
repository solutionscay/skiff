//! The ledger's SQLite schema: opening a ledger, and the migrations that bring an older one up to date.

use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{Connection, TransactionBehavior};
use skiff_core::state;

use super::path;
use skiff_client::ledger::VERSION;

pub(super) const TASKS: &str = "
CREATE TABLE IF NOT EXISTS tasks (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  uid         TEXT NOT NULL UNIQUE,
  kind        TEXT NOT NULL DEFAULT 'task' CHECK (kind IN ('task', 'plan', 'handoff')),
  parent      TEXT,
  pane_id     TEXT,
  pane_gen    INTEGER,
  project     TEXT NOT NULL DEFAULT '',
  task        TEXT NOT NULL,
  sent_at     TEXT NOT NULL,
  state       TEXT NOT NULL CHECK (state IN ('sent', 'pending', 'blocked', 'done')),
  result_path TEXT,
  ref         TEXT,
  updated_at  TEXT NOT NULL,
  type        TEXT,
  socket      TEXT,
  reported_at TEXT,
  title       TEXT,
  closed_at   TEXT,
  gone_at     TEXT,
  owner       TEXT NOT NULL DEFAULT 'grand',
  reopened_at TEXT,
  work_dir    TEXT,
  flushed_at  TEXT,
  outcome     TEXT,
  expects     TEXT,
  commit_ref  TEXT,
  schedule    TEXT
);
";

/// A task's state change, a new task, or a task that moves into work clears
/// its work head's `reopened_at`: the work may close by itself again (see
/// [`super::auto_close`]). The head of a hand-off's task is two steps up.
const REOPEN_ENDS: &str = "
CREATE TRIGGER IF NOT EXISTS reopen_ends_on_state AFTER UPDATE OF state, parent ON tasks
WHEN OLD.state IS NOT NEW.state OR OLD.parent IS NOT NEW.parent
BEGIN
  UPDATE tasks SET reopened_at = NULL
  WHERE uid = coalesce((SELECT h.parent FROM tasks h WHERE h.uid = NEW.parent), NEW.parent, NEW.uid) AND reopened_at IS NOT NULL;
END;
CREATE TRIGGER IF NOT EXISTS reopen_ends_on_add AFTER INSERT ON tasks
WHEN NEW.parent IS NOT NULL
BEGIN
  UPDATE tasks SET reopened_at = NULL
  WHERE uid = coalesce((SELECT h.parent FROM tasks h WHERE h.uid = NEW.parent), NEW.parent) AND reopened_at IS NOT NULL;
END;
";

/// The one Skiff agent session that changes this ledger, and its socket.
/// `skiff skipper` and the agent's `skiff watch` record it.
pub(super) const OWNER: &str = "
CREATE TABLE IF NOT EXISTS owner (
  id      INTEGER PRIMARY KEY CHECK (id = 1),
  session TEXT NOT NULL,
  socket  TEXT NOT NULL,
  since   TEXT NOT NULL
);
";

/// Every uid the ledger gave out, so a removed row's uid is not given again.
pub(super) const UIDS: &str = "CREATE TABLE IF NOT EXISTS uids (uid TEXT PRIMARY KEY);";

/// Each attempt to deliver a row's text to a session (#246): written before
/// the text goes in, with what goes in, then settled with what came of it.
/// `kind` is `send`, a task or hand-off sent to its pane, or `report`, a
/// child's report typed into its parent. `evidence` stays empty when nothing
/// settled it: the process ended between the two writes. A terminal write
/// and a SQLite write are not one step, so no attempt claims exactly once.
const DELIVERIES: &str = "
CREATE TABLE IF NOT EXISTS deliveries (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  task        TEXT NOT NULL,
  kind        TEXT NOT NULL CHECK (kind IN ('send', 'report')),
  session     TEXT NOT NULL,
  session_gen INTEGER,
  bytes       INTEGER NOT NULL,
  sha256      TEXT NOT NULL,
  started_at  TEXT NOT NULL,
  evidence    TEXT,
  code        INTEGER,
  failure     TEXT,
  ended_at    TEXT
);
CREATE INDEX IF NOT EXISTS deliveries_task ON deliveries (task);
CREATE TRIGGER IF NOT EXISTS deliveries_go_with_their_row AFTER DELETE ON tasks
BEGIN
  DELETE FROM deliveries WHERE task = OLD.uid;
END;
";

/// UTC, to the second, set by SQLite.
pub(super) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

/// Opens the ledger, making it on first use. The agent's folder is made
/// first when it is missing, as the app makes it at start.
pub(super) fn open() -> Result<Connection> {
    if std::env::var_os("SKIFF_LEDGER").is_none() {
        skiff_client::skipper::make_folder(&skiff_core::config::load()?)?;
    }
    open_at(&path()?)
}

/// Ledger files this process brought to the current shape, by path and
/// inode. Later opens skip the schema statements for the same file.
/// A replacement ledger gets its own schema check.
static READY: std::sync::Mutex<Vec<(std::path::PathBuf, u64, u64)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn identity(file: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(file).ok().map(|m| (m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        None
    }
}

pub(super) fn open_at(file: &Path) -> Result<Connection> {
    if let Some((dev, ino)) = identity(file) {
        if READY.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(p, d, i)| p == file && *d == dev && *i == ino) {
            // A file made again can reuse the inode: a new one has no version.
            let db = connect(file)?;
            let v: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
            if v >= VERSION {
                return Ok(db);
            }
        }
    }
    let db = shape(file)?;
    if let Some((dev, ino)) = identity(file) {
        let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
        ready.retain(|(p, _, _)| p != file);
        ready.push((file.to_path_buf(), dev, ino));
    }
    Ok(db)
}

/// Opens `file` and brings it to the current shape.
fn shape(file: &Path) -> Result<Connection> {
    let mut db = connect(file)?;
    if outdated(&db)? {
        drop(db);
        let old = file.with_extension("db.old");
        std::fs::rename(file, &old).with_context(|| format!("move {} aside", file.display()))?;
        for ext in ["db-wal", "db-shm"] {
            let _ = std::fs::remove_file(file.with_extension(ext));
        }
        eprintln!("skiff: the ledger had an old format; it is now {}, and a new ledger starts empty", old.display());
        db = connect(file)?;
    }
    db.execute_batch(TASKS)?;
    db.execute_batch(UIDS)?;
    db.execute_batch(OWNER)?;
    migrate(&mut db)?;
    db.execute_batch(REOPEN_ENDS)?;
    // 12 to 13: the table, empty. No send before it left a record.
    db.execute_batch(DELIVERIES)?;
    // 13 to 14: the table, empty, and `tasks.schedule` (in `migrate`). No
    // row before it is a run.
    db.execute_batch(skiff_client::schedule::SCHEDULES)?;
    // The outbox columns of the notice states. They only add: version 15 stays.
    skiff_client::ledger::outbox_ready(&db)?;
    move_prompts(&mut db, file)?;
    schedule_rules(&mut db)?;
    // Each schedule made before the setting reports to Admiral, as it did.
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('schedules') WHERE name='report')", [], |r| r.get::<_, bool>(0))? {
        db.execute("ALTER TABLE schedules ADD COLUMN report INTEGER NOT NULL DEFAULT 1", [])?;
    }
    // A continuous schedule has no time. One made before this rule kept the
    // cron line of the timed schedule it was.
    db.execute("UPDATE schedules SET cron = '' WHERE continuous = 1 AND cron != ''", [])?;
    // 15 to 16: the journal and its triggers. After every column is there:
    // a trigger names them all. The change only adds, so a version 15 skiff
    // reads and writes the file, and its writes are journaled too.
    db.execute_batch(&skiff_client::ledger::journal_sql())?;
    // Only up: an older skiff that opens the file stamps its own version, and
    // must not undo a newer one's. The columns, not the stamp, tell the shape.
    let v: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if v < VERSION {
        db.pragma_update(None, "user_version", VERSION)?;
    }
    Ok(db)
}

/// Each step adds one column in place, when the file lacks it:
///
/// - 3 to 4: `socket`. Every row before it went out on the live daemon, the
///   only one with a Skiff agent.
/// - 4 to 5: `reported_at`. Every row stays not reported: the migration
///   cannot tell what the person saw.
/// - 5 to 6: `title`. Every row stays with none: the app takes one from the
///   task text.
/// - 6 to 7: `closed_at`. All work stays open: only the person can say that
///   work is over.
/// - 7 to 8: `gone_at`. No row has it: the next read with the session list
///   closes the tasks whose panes are gone.
/// - 8 to 9: `owner`, and the `handoff` kind. The table is built again in
///   the new shape, each row with its id and owner `grand`: before project
///   Skippers, the grand Skipper owned every row.
/// - 9 to 10: `reopened_at`. No work has it: work that is done and reported
///   closes at the next write (see [`super::auto_close`]).
/// - 10 to 11: `work_dir` and `flushed_at`. No row has them: a row from
///   before work folders keeps its result path, with no folder.
/// - 13 to 14: `schedule`. No row before it is a schedule's run.
/// - 11 to 12: `outcome`, `expects` and `commit_ref`. A task skiff set done
///   because its pane was gone takes the outcome `unobserved`. Every other
///   row has none: the migration cannot tell how a done task ended.
fn migrate(db: &mut Connection) -> Result<()> {
    add_column(db, "socket", |tx| {
        tx.execute("UPDATE tasks SET socket = ?1 WHERE kind = 'task'", [state::live_socket().display().to_string()])?;
        Ok(())
    })?;
    add_column(db, "reported_at", |_| Ok(()))?;
    add_column(db, "title", |_| Ok(()))?;
    add_column(db, "closed_at", |_| Ok(()))?;
    add_column(db, "gone_at", |_| Ok(()))?;
    add_owner(db)?;
    add_column(db, "reopened_at", |_| Ok(()))?;
    add_column(db, "work_dir", |_| Ok(()))?;
    add_column(db, "flushed_at", |_| Ok(()))?;
    add_column(db, "outcome", |tx| {
        tx.execute("UPDATE tasks SET outcome = 'unobserved' WHERE state = 'done' AND gone_at IS NOT NULL", [])?;
        Ok(())
    })?;
    add_column(db, "expects", |_| Ok(()))?;
    add_column(db, "commit_ref", |_| Ok(()))?;
    add_column(db, "schedule", |_| Ok(()))
}

/// 16 to 17. Seed the lifetime count from retained runs once. Keep the
/// newest run for settlement, including a pending delivery across an upgrade.
fn schedule_rules(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('schedules') WHERE name='run_count')", [], |r| r.get::<_, bool>(0))? {
        tx.execute_batch("
            ALTER TABLE schedules ADD COLUMN continuous INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE schedules ADD COLUMN max_runs INTEGER CHECK (max_runs > 0);
            ALTER TABLE schedules ADD COLUMN goal_check TEXT;
            ALTER TABLE schedules ADD COLUMN run_count INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE schedules ADD COLUMN stop_reason TEXT;
            ALTER TABLE schedules ADD COLUMN last_check TEXT;
            ALTER TABLE schedules ADD COLUMN failures INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE schedules ADD COLUMN active_run TEXT;
            ALTER TABLE schedules ADD COLUMN phase TEXT;
            ALTER TABLE schedules ADD COLUMN worker INTEGER;
            ALTER TABLE schedules ADD COLUMN turn_seq INTEGER;
            UPDATE schedules SET run_count = (SELECT count(*) FROM tasks WHERE schedule = schedules.uid),
                active_run = (SELECT uid FROM tasks WHERE schedule = schedules.uid ORDER BY id DESC LIMIT 1);
            UPDATE schedules SET active_run = NULL WHERE
                EXISTS (SELECT 1 FROM tasks WHERE uid = active_run AND state = 'done')
                AND NOT EXISTS (SELECT 1 FROM tasks WHERE parent = active_run AND state != 'done');
            UPDATE schedules SET phase = CASE WHEN (SELECT state FROM tasks WHERE uid = active_run) = 'pending'
                THEN 'pending' ELSE 'settle' END WHERE active_run IS NOT NULL;
        ")?;
    }
    tx.commit()?;
    Ok(())
}

/// The 14 to 15 step: each schedule's `text` goes to its prompt file,
/// `schedules/<uid>.md` beside the ledger, then the column goes. A file that
/// is there already stays as it is. One transaction, so a second open finds
/// no column and does nothing.
fn move_prompts(db: &mut Connection, file: &Path) -> Result<()> {
    let has = |db: &Connection| -> rusqlite::Result<bool> {
        db.query_row("SELECT count(*) FROM pragma_table_info('schedules') WHERE name = 'text'", [], |r| r.get::<_, i64>(0)).map(|n| n > 0)
    };
    if !has(db)? {
        return Ok(());
    }
    let dir = file.parent().context("the ledger has no folder")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if has(&tx)? {
        let rows: Vec<(String, String, String)> = {
            let mut st = tx.prepare("SELECT uid, name, text FROM schedules WHERE text IS NOT NULL AND trim(text) <> ''")?;
            let out = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
            out
        };
        for (uid, name, text) in rows {
            if !skiff_client::schedule::prompt_file(dir, &uid)?.exists() {
                skiff_client::schedule::write_prompt(dir, &uid, &name, &text)?;
            }
        }
        tx.execute_batch("ALTER TABLE schedules DROP COLUMN text")?;
    }
    tx.commit()?;
    Ok(())
}

/// The 8 to 9 step. SQLite cannot change a CHECK in place, so the rows move
/// to a new table, in one transaction.
fn add_owner(db: &mut Connection) -> Result<()> {
    let has = |db: &Connection| -> rusqlite::Result<bool> {
        db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name = 'owner'", [], |r| r.get::<_, i64>(0)).map(|n| n > 0)
    };
    if has(db)? {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !has(&tx)? {
        let old = "id, uid, kind, parent, pane_id, pane_gen, project, task, sent_at, state, result_path, ref, updated_at, type, socket, reported_at, title, closed_at, gone_at";
        // Version 9's shape: the later columns come in the next steps.
        tx.execute_batch(&TASKS.replace("IF NOT EXISTS tasks", "tasks_9").replace(",\n  reopened_at TEXT,\n  work_dir    TEXT,\n  flushed_at  TEXT,\n  outcome     TEXT,\n  expects     TEXT,\n  commit_ref  TEXT,\n  schedule    TEXT", ""))?;
        tx.execute_batch(&format!("INSERT INTO tasks_9 ({old}, owner) SELECT {old}, 'grand' FROM tasks; DROP TABLE tasks; ALTER TABLE tasks_9 RENAME TO tasks;"))?;
    }
    tx.commit()?;
    Ok(())
}

/// Adds the column `name TEXT` to `tasks` and runs `fill`, unless it is
/// there. One transaction, so two first opens at once add it once.
fn add_column(db: &mut Connection, name: &str, fill: impl FnOnce(&Connection) -> Result<()>) -> Result<()> {
    let has = |db: &Connection| -> rusqlite::Result<bool> {
        db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name = ?1", [name], |r| r.get::<_, i64>(0)).map(|n| n > 0)
    };
    if has(db)? {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !has(&tx)? {
        tx.execute_batch(&format!("ALTER TABLE tasks ADD COLUMN {name} TEXT"))?;
        fill(&tx)?;
    }
    tx.commit()?;
    Ok(())
}

fn connect(file: &Path) -> Result<Connection> {
    skiff_core::private_file::prepare_database(file).with_context(|| format!("prepare {}", file.display()))?;
    let db = Connection::open(file).with_context(|| format!("open {}", file.display()))?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    // A debug build takes a page limit, so a test meets SQLITE_FULL on a
    // disk that has room. SQLite never sets it under the file's size.
    if cfg!(debug_assertions) {
        if let Some(pages) = std::env::var("SKIFF_TEST_LEDGER_PAGES").ok().and_then(|v| v.parse::<u32>().ok()) {
            db.query_row(&format!("PRAGMA max_page_count = {pages}"), [], |_| Ok(()))?;
        }
    }
    Ok(db)
}

/// With less free space than this, an SQLite I/O error is the full disk.
/// SQLite does not keep the system's error, and the WAL and its index need
/// less than this to start.
const FULL_BYTES: u64 = 1024 * 1024;

/// The ledger file, and the free space of the disk that holds it: read at
/// the nearest folder that exists.
fn free() -> Option<(std::path::PathBuf, u64)> {
    let file = path().ok()?;
    let dir = file.ancestors().skip(1).find(|d| d.is_dir())?;
    let free = state::free_bytes(dir)?;
    Some((file, free))
}

/// What to say when the ledger's disk has under [`state::LOW_BYTES`] free.
pub fn low() -> Option<String> {
    let (file, free) = free()?;
    (free < state::LOW_BYTES).then(|| format!("the disk that holds {} is low: {} free", file.display(), skiff_core::files::human(free)))
}

/// What to say when `e` is the ledger's full disk: SQLite's `SQLITE_FULL`,
/// an SQLite I/O or open error with almost no free space, or the system's
/// "no space left" for a file beside the ledger. Else `None`.
pub fn full(e: &anyhow::Error) -> Option<String> {
    use rusqlite::ErrorCode::{CannotOpen, DiskFull, SystemIoFailure};
    let space = free();
    let tight = space.as_ref().is_some_and(|(_, free)| *free < FULL_BYTES);
    let is_full = e.chain().any(|c| {
        if let Some(rusqlite::Error::SqliteFailure(f, _)) = c.downcast_ref::<rusqlite::Error>() {
            return f.code == DiskFull || (tight && matches!(f.code, SystemIoFailure | CannotOpen));
        }
        c.downcast_ref::<std::io::Error>().is_some_and(|io| io.raw_os_error() == Some(libc::ENOSPC))
    });
    if !is_full {
        return None;
    }
    Some(match space {
        Some((file, free)) => format!("the disk that holds {} is full: {} free", file.display(), skiff_core::files::human(free)),
        None => "the disk that holds the ledger is full".to_string(),
    })
}

/// A `tasks` table from before version 3, which this build does not read.
fn outdated(db: &Connection) -> Result<bool> {
    let cols: i64 = db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name IN ('uid', 'type')", [], |r| r.get(0))?;
    let table: i64 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'tasks'", [], |r| r.get(0))?;
    Ok(table > 0 && cols < 2)
}

//! The scheduler's clock (#262). Each half minute with schedules, skiffd runs `skiff schedule
//! tick` from beside its own binary: the CLI reads the ledger's schedules,
//! starts the due runs and sends the pending agent steps again. The CLI stays
//! the only writer of the ledger; skiffd only keeps the time, so schedules
//! run while the app is closed.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

/// How often the CLI looks for due schedules.
const EVERY: Duration = Duration::from_secs(30);
/// A tick that takes longer is stopped. The next one starts on time.
const LIMIT: Duration = Duration::from_secs(120);

/// The `skiff` CLI shipped beside this daemon. None: no CLI, no schedules.
pub(crate) fn cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let cli = exe.parent()?.join("skiff");
    cli.is_file().then_some(cli)
}

/// An old ledger can lack the table. Leave read errors to the normal tick,
/// which can migrate the database and report failures.
fn has_schedules(path: &Path) -> rusqlite::Result<bool> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let table: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schedules')", [], |r| r.get(0))?;
    if !table {
        return Ok(false);
    }
    db.query_row("SELECT EXISTS(SELECT 1 FROM schedules)", [], |r| r.get(0))
}

/// Starts the clock. `SKIFF_SCHEDULES=0` turns it off.
pub fn spawn() {
    if std::env::var("SKIFF_SCHEDULES").as_deref() == Ok("0") {
        tracing::info!("schedules: off (SKIFF_SCHEDULES=0)");
        return;
    }
    tokio::spawn(async {
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if let Ok(path) = skiff_client::ledger::path() {
                if matches!(path.try_exists(), Ok(false)) || matches!(has_schedules(&path), Ok(false)) {
                    continue;
                }
            }
            // Looked up each time: a reload or an update may bring the CLI.
            let Some(cli) = cli() else { continue };
            let mut cmd = tokio::process::Command::new(&cli);
            cmd.arg("--socket")
                .arg(crate::paths::socket())
                .args(["schedule", "tick"])
                .env_remove("SKIFF_SESSION")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            let out = match cmd.spawn() {
                Ok(child) => tokio::time::timeout(LIMIT, child.wait_with_output()).await,
                Err(e) => {
                    tracing::warn!("schedules: cannot start {}: {e}", cli.display());
                    continue;
                }
            };
            match out {
                Ok(Ok(o)) if !o.status.success() => {
                    tracing::warn!("schedules: tick failed: {}", String::from_utf8_lossy(&o.stderr).trim());
                }
                Ok(Err(e)) => tracing::warn!("schedules: tick did not end: {e}"),
                Err(_) => tracing::warn!("schedules: tick stopped after {} s", LIMIT.as_secs()),
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_check_sees_the_first_row_on_the_next_read() {
        let path = std::env::temp_dir().join(format!("skiff-schedule-{}.db", uuid::Uuid::new_v4()));
        let db = Connection::open(&path).unwrap();
        assert!(!has_schedules(&path).unwrap());
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE schedules(id INTEGER)").unwrap();
        assert!(!has_schedules(&path).unwrap());
        db.execute("INSERT INTO schedules VALUES (1)", []).unwrap();
        assert!(has_schedules(&path).unwrap());
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}

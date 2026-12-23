//! `disk_use@1` (#307): the stores this Host's skiffd writes, for Settings ›
//! Disk use: the session log and the event log, with their size on disk,
//! what they hold and how many days they keep. Reads only. The session log
//! is opened read-only; the event log's count comes from skiffd. The app
//! reads them here for its own computer, and `skiff-host` for a remote Host.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use skiff_host_api::{HostDiskStores, HostStore};

/// The event log's reserve file beside it, which skiffd writes.
const RESERVE: &str = "events.reserve";
/// How long skiffd may take to give the event log's status.
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);

/// The size of `file` with its `-wal`, `-shm` and `-journal` files.
pub fn size_on_disk(file: &Path) -> u64 {
    ["", "-wal", "-shm", "-journal"]
        .iter()
        .filter_map(|x| {
            let mut p = file.as_os_str().to_owned();
            p.push(x);
            std::fs::symlink_metadata(PathBuf::from(p)).ok()
        })
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// The rows of the session log: its sessions and their state changes.
fn log_rows(file: &Path) -> Option<u64> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    db.busy_timeout(Duration::from_secs(2)).ok()?;
    let n: i64 = db
        .query_row("SELECT (SELECT count(*) FROM sessions) + (SELECT count(*) FROM transitions)", [], |r| r.get(0))
        .ok()?;
    u64::try_from(n).ok()
}

/// The events the log holds now, from skiffd's own status. `None`: skiffd
/// did not answer, or has no event log.
async fn events() -> Option<u64> {
    let socket = skiff_core::state::socket();
    let read = async {
        let c = crate::Client::connect(&socket).await.ok()?;
        c.events_status().await.ok().flatten()
    };
    let s = tokio::time::timeout(STATUS_TIMEOUT, read).await.ok().flatten()?;
    if s.state == skiff_core::events::OFF {
        return None;
    }
    Some(if s.oldest == 0 { 0 } else { s.head.saturating_sub(s.oldest) + 1 })
}

/// The session log and the event log of this Host, as the page shows them.
pub async fn disk_stores() -> HostDiskStores {
    let cfg = skiff_core::config::load().unwrap_or_default();
    let log = skiff_core::state::session_log_path();
    let session_log = log.is_file().then(|| HostStore { bytes: size_on_disk(&log), count: log_rows(&log), reserve: 0, days: cfg.sessions.log_days() });
    let file = skiff_core::state::events_path();
    let event_log = if file.is_file() {
        let reserve = file.with_file_name(RESERVE);
        let reserve = std::fs::symlink_metadata(&reserve).ok().filter(|m| m.is_file()).map_or(0, |m| m.len());
        Some(HostStore { bytes: size_on_disk(&file), count: events().await, reserve, days: cfg.events.days() })
    } else {
        None
    };
    HostDiskStores { session_log, event_log }
}

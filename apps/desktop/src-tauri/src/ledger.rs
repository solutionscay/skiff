//! Skipper's ledger for the panel beside its pane, from the selected Host
//! (`ledger@1`): This Mac and an SSH Host alike. The Host reads its own
//! `ledger.db` read-only and serves a row's result as bounded text or bytes.
//! Nothing here opens a ledger, a result or its path, and nothing writes:
//! only Skipper changes rows, through `skiff ledger` on the Host. A result
//! on this computer opens through `commands::open_ledger_result`.

use std::{sync::atomic::Ordering, time::Duration};

use skiff_host_api::{HostFile, HostLedgerRow, HostSessionLog};
use tauri::{AppHandle, Emitter};
use crate::routes::Routed;

use crate::connection::{data_now, data_read, HostState};

/// The page reads the ledger again on this event.
const LEDGER_CHANGED: &str = "skiff:ledger-changed";

/// How often the watcher asks the Host for the ledger's stamp.
const TICK: Duration = Duration::from_secs(1);
/// A remote Host is asked less often: each ask crosses the link.
const REMOTE_TICK: Duration = Duration::from_secs(3);

/// Every row the panel shows, oldest first. Plans carry the state their
/// tasks give them. A Host with no `ledger.db` gives none.
#[tauri::command]
pub async fn ledger_rows(app: Routed) -> Result<Vec<HostLedgerRow>, String> {
    data_read(&app, |c| async move { skiff_client::host::data::ledger_rows(&c).await }).await
}

/// The Host's session state log for `[from, to]` (Unix ms), with spans
/// shorter than `min_ms` merged (`session_log@1`, #306). The Recorder draws
/// its lanes from it. A Host with no log gives an empty one. `tasks`: with
/// the ledger's work in the window.
#[tauri::command]
pub async fn session_log(app: Routed, from: u64, to: u64, min_ms: u64, tasks: Option<bool>) -> Result<HostSessionLog, String> {
    let tasks = tasks.unwrap_or(false);
    data_read(&app, |c| async move { skiff_client::host::data::session_log(&c, from, to, min_ms, tasks).await }).await
}

/// A row's result, read by the Host from the path its row records, for the
/// page's own viewer. No path is named here, and nothing is opened on this Mac.
#[tauri::command]
pub async fn ledger_result(app: Routed, uid: String) -> Result<HostFile, String> {
    data_read(&app, |c| async move { skiff_client::host::data::ledger_result(&c, &uid).await }).await
}

/// What the watcher saw last: the data connection and the Host's stamp.
type Seen = Option<(u64, String)>;

/// Runs at app start for the app's lifetime. Emits [`LEDGER_CHANGED`] when
/// the selected Host's ledger stamp changes, or when a new data connection
/// (a reconnect, a Host switch, a restarted `skiff-host`) may bring other
/// rows. It asks only over a live session plane and never starts skiffd.
pub fn watch(app: AppHandle, state: std::sync::Arc<HostState>) {
    tauri::async_runtime::spawn(async move {
        let mut last = None;
        loop {
            if state.retired.load(std::sync::atomic::Ordering::Acquire) { return; }
            let route = state.address.get();
            let tick = if state.remote() { REMOTE_TICK } else { TICK };
            if look(&state, &mut last).await {
                let _ = app.emit(LEDGER_CHANGED, &route);
            }
            tokio::time::sleep(tick).await;
        }
    });
}

/// One tick. True when the ledger may have changed since the last tick.
async fn look(app: &HostState, last: &mut Seen) -> bool {
    if app.live_session().await.is_none() {
        return false;
    }
    if data_now(app).await.is_ok_and(|c| c.hello().require(&skiff_host_api::Capability::data_events()).is_ok()) { return false; }
    let stamp = data_read(app, |c| async move { skiff_client::host::data::ledger_stamp(&c).await }).await;
    let Ok(stamp) = stamp else { return false };
    seen(last, (app.data_gen.load(Ordering::SeqCst), stamp))
}

/// Notes a stamp read. True when it differs from the last one, the first
/// read included: a Host whose ledger could not be read before (its service
/// or capability came late) is read now, even when the ledger did not change.
fn seen(last: &mut Seen, now: (u64, String)) -> bool {
    let changed = last.as_ref() != Some(&now);
    *last = Some(now);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_stamp_read_reads_the_ledger_then_only_a_change_does() {
        let mut last = None;
        assert!(seen(&mut last, (1, "a".into())), "the first stamp the Host gives");
        assert!(!seen(&mut last, (1, "a".into())), "the same ledger on the same connection");
        assert!(seen(&mut last, (1, "b".into())), "a write");
        assert!(seen(&mut last, (2, "b".into())), "a new data connection");
    }
}

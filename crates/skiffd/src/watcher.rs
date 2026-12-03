//! The watcher's supervisor (#320). `skiff watch` tells each Skipper what
//! its task panes did. It ends when no Skipper runs, and until now only the
//! app or skiff-host started it again. skiffd now keeps it running: every
//! few seconds, when a Skipper's session runs and nobody holds the watch
//! lock, it starts the `skiff` beside its own binary.
//!
//! The lock keeps the watcher to one copy, so the app's and skiff-host's
//! own starts find it held and do nothing.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use skiff_core::session::{SessionInfo, SessionState};

use crate::session::SessionPool;

/// How often skiffd looks for a Skipper with no watcher.
const EVERY: Duration = Duration::from_secs(5);
/// The longest wait before the next start, after starts that did not last.
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// A watcher that held the lock this long counts as a good start.
const SETTLED: Duration = Duration::from_secs(60);

/// The `skiff` CLI shipped beside this daemon. None: no CLI, no watcher.
fn cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let cli = exe.parent()?.join("skiff");
    cli.is_file().then_some(cli)
}

/// The session a watcher starts for: the Skiff agent's, else the first
/// project or fleet Skipper's. The watcher follows every Skipper once it runs.
fn skipper(all: &[SessionInfo]) -> Option<&SessionInfo> {
    let live = |s: &&SessionInfo| s.state != SessionState::Done && !s.peek;
    all.iter().filter(live).find(|s| s.coordinator).or_else(|| all.iter().filter(live).find(|s| s.skipper.is_some()))
}

/// The wait before start number `fails + 1`: 1 s, then twice as long each
/// time, up to [`BACKOFF_MAX`].
fn backoff(fails: u32) -> Duration {
    Duration::from_secs(1u64 << fails.saturating_sub(1).min(6)).min(BACKOFF_MAX)
}

/// Starts the supervisor. `SKIFF_WATCHER=0` turns it off, for tests.
pub fn spawn(pool: Arc<SessionPool>) {
    if std::env::var("SKIFF_WATCHER").as_deref() == Ok("0") {
        tracing::info!("watcher: not supervised (SKIFF_WATCHER=0)");
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // When this daemon last started a watcher that it has not seen end.
        let mut started: Option<Instant> = None;
        // Starts in a row that ended while a Skipper ran, and the time
        // before which the next one waits.
        let mut fails = 0u32;
        let mut not_before = Instant::now();
        loop {
            tick.tick().await;
            let all = pool.list();
            let Some(session) = skipper(&all).map(|s| s.id.clone()) else {
                // The watcher ends by itself when no Skipper runs: no failure.
                started = None;
                fails = 0;
                continue;
            };
            let socket = crate::paths::socket();
            let held = {
                let socket = socket.clone();
                tokio::task::spawn_blocking(move || skiff_client::skipper::watch_status(&socket).map(|l| l.held)).await
            };
            match held {
                Ok(Ok(true)) => {
                    if started.is_some_and(|t| t.elapsed() >= SETTLED) {
                        fails = 0;
                    }
                    continue;
                }
                Ok(Ok(false)) => {}
                Ok(Err(e)) => {
                    tracing::warn!("watcher: cannot read the watch lock: {e:#}");
                    continue;
                }
                Err(_) => continue,
            }
            // It ended while a Skipper runs: an exit that is not 0.
            if started.take().is_some() {
                fails += 1;
                not_before = Instant::now() + backoff(fails);
                tracing::warn!("watcher: it ended while a Skipper runs; the next start waits {} s", backoff(fails).as_secs());
            }
            if Instant::now() < not_before {
                continue;
            }
            // Looked up each time: a reload or an update may bring the CLI.
            let Some(cli) = cli() else { continue };
            // No desktop notification from this watcher: the app sends its
            // own, and "needs you" shows on the session.
            let did = tokio::task::spawn_blocking(move || skiff_client::skipper::start_watch(&socket, &cli, &session, false)).await;
            match did {
                Ok(Ok(true)) => {
                    tracing::info!("watcher: started");
                    started = Some(Instant::now());
                }
                // Another start took the lock first.
                Ok(Ok(false)) => {}
                Ok(Err(e)) => tracing::warn!("watcher: cannot start it: {e:#}"),
                Err(_) => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::backoff;

    #[test]
    fn the_wait_doubles_from_one_second_to_a_minute() {
        let secs: Vec<u64> = (1..=8).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(secs, [1, 2, 4, 8, 16, 32, 60, 60]);
    }
}

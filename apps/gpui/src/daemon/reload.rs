//! A local handover uses the displayed client, even in attach-only mode.
//! A refused or unverified reload never authorizes a shutdown.
//!
//! The handover format decides, not the client protocol: a new app runs a
//! reload by itself whenever the bundled skiffd reads the running daemon's
//! handover, and asks for a restart only when it cannot.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Result, ensure};
use skiff_client::{
    Client, DaemonInfo,
    update::{self, Handover, Target},
};
use skiff_core::{VERSION, session::SessionState};
#[cfg(test)]
use skiff_core::PROTOCOL;
use tokio::time::{sleep, timeout};

use crate::i18n::{arg, tr};

pub(crate) enum Offer {
    None,
    /// The bundled skiffd of this version adopts every session.
    Reload(String),
    Restart,
    Unavailable(String),
}

fn offer(info: &DaemonInfo, target: &Target) -> Offer {
    // A package updated in place can put a newer skiffd beside this app.
    if skiff_core::compare_versions(&target.version, VERSION).is_lt() {
        return Offer::Unavailable(arg("daemon.bundleVersion", "version", VERSION));
    }
    match update::handover(info, target) {
        Handover::Ready => Offer::Reload(target.version.clone()),
        Handover::NotNewer => Offer::None,
        Handover::Blocked(_) => Offer::Restart,
    }
}

/// The bundled skiffd, and when it last changed on disk.
pub(crate) fn bundled_stamp() -> Option<std::time::SystemTime> {
    let binary = std::env::current_exe().ok()?.with_file_name("skiffd");
    binary.metadata().ok()?.modified().ok()
}

async fn bundled() -> Result<(PathBuf, Target)> {
    let binary = std::env::current_exe()?.with_file_name("skiffd");
    let target = update::reload_info(&binary)
        .await
        .map_err(anyhow::Error::msg)?;
    Ok((binary, target))
}

pub(crate) async fn check(info: &DaemonInfo) -> Offer {
    let current = !skiff_core::compare_versions(&info.version, VERSION).is_lt();
    match bundled().await {
        Ok((_, target)) => offer(info, &target),
        Err(_) if current => Offer::None,
        Err(e) if skiff_core::compatible_protocol(info.protocol) => Offer::Unavailable(e.to_string()),
        Err(_) => Offer::Restart,
    }
}

async fn live(client: &Client) -> Result<HashMap<String, Option<u32>>> {
    Ok(client
        .list_sessions()
        .await?
        .into_iter()
        .filter(|s| s.state != SessionState::Done)
        .map(|s| (s.id, s.pid))
        .collect())
}

/// What a reload kept. `lost`: the ids of sessions that did not survive.
pub(crate) struct Kept {
    pub from: String,
    pub to: String,
    pub kept: usize,
    pub lost: Vec<String>,
}

pub(crate) async fn run(client: &Client, socket: &Path) -> Result<Kept> {
    // The bundle can change between the check and the reload.
    let before = client.daemon_info().await?;
    let (binary, target) = bundled().await?;
    ensure!(
        matches!(offer(&before, &target), Offer::Reload(_)),
        tr("daemon.reloadChanged")
    );
    let sessions = live(client).await?;
    timeout(Duration::from_secs(30), client.reload(Some(binary))).await??;

    // The socket closing also happens on an unrelated disconnect. Prove the
    // handover on a fresh connection, independently of the view reconnect.
    timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(next) = Client::connect(socket).await
                && let Ok(after) = next.daemon_info().await
            {
                ensure!(
                    after.pid == before.pid
                        && skiff_core::compatible_protocol(after.protocol)
                        && after.version == target.version,
                    tr("daemon.reloadChanged")
                );
                let now = live(&next).await?;
                let lost = lost_sessions(&sessions, &now);
                return Ok(Kept {
                    from: before.version.clone(),
                    to: after.version,
                    kept: sessions.len() - lost.len(),
                    lost,
                });
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await?
}

fn lost_sessions(
    sessions: &HashMap<String, Option<u32>>,
    now: &HashMap<String, Option<u32>>,
) -> Vec<String> {
    let mut lost: Vec<_> = sessions
        .iter()
        .filter(|(id, pid)| now.get(*id) != Some(pid))
        .map(|(id, _)| id.clone())
        .collect();
    lost.sort();
    lost
}

#[cfg(test)]
mod tests {
    use super::*;

    fn daemon(protocol: u32, state: u32) -> DaemonInfo {
        DaemonInfo {
            version: "0.6.73".into(),
            protocol,
            reload_state: Some(state),
            pid: Some(42),
            debug: None,
            identity: None,
            features: vec![],
        }
    }

    fn bundle() -> Target {
        Target { version: VERSION.into(), handover: vec![2, 3] }
    }

    #[test]
    fn local_handover_needs_no_restart_permission() {
        assert!(matches!(offer(&daemon(PROTOCOL, 3), &bundle()), Offer::Reload(_)));
        let sessions = HashMap::from([("pane".to_string(), Some(17))]);
        assert!(lost_sessions(&sessions, &sessions).is_empty());
        assert_eq!(lost_sessions(&sessions, &HashMap::new()), ["pane"]);
        assert_eq!(lost_sessions(&sessions, &HashMap::from([("pane".to_string(), Some(18))])), ["pane"]);
        assert!(matches!(offer(&daemon(PROTOCOL, 4), &bundle()), Offer::Restart));
    }

    /// 0.6.77 spoke protocol 28 and handover 3; 0.6.78 speaks 29 and reads
    /// handover 3. The protocol bump alone must not ask for a restart.
    #[test]
    fn protocol_bump_with_same_handover_offers_reload() {
        assert!(matches!(offer(&daemon(PROTOCOL - 1, 3), &bundle()), Offer::Reload(v) if v == VERSION));
        let mut old = daemon(PROTOCOL - 1, 3);
        old.reload_state = None;
        assert!(matches!(offer(&old, &bundle()), Offer::Restart));
    }
}

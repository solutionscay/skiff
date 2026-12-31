//! A local handover uses the displayed client, even in attach-only mode.
//! A refused or unverified reload never authorizes a shutdown.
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
use skiff_core::{PROTOCOL, VERSION, session::SessionState};
use tokio::time::{sleep, timeout};

use crate::i18n::{arg, tr};

pub(crate) enum Offer {
    None,
    Reload,
    Restart,
    Unavailable(String),
}

fn offer(info: &DaemonInfo, target: &Target) -> Offer {
    if target.version != VERSION {
        return Offer::Unavailable(arg("daemon.bundleVersion", "version", VERSION));
    }
    match update::handover(info, target) {
        Handover::Ready if info.protocol == PROTOCOL => Offer::Reload,
        Handover::NotNewer => Offer::None,
        _ => Offer::Restart,
    }
}

async fn bundled() -> Result<(PathBuf, Target)> {
    let binary = std::env::current_exe()?.with_file_name("skiffd");
    let target = update::reload_info(&binary)
        .await
        .map_err(anyhow::Error::msg)?;
    Ok((binary, target))
}

pub(crate) async fn check(info: &DaemonInfo) -> Offer {
    if info.protocol != PROTOCOL {
        return Offer::Restart;
    }
    if !skiff_core::compare_versions(&info.version, VERSION).is_lt() {
        return Offer::None;
    }
    match bundled().await {
        Ok((_, target)) => offer(info, &target),
        Err(e) => Offer::Unavailable(e.to_string()),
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

pub(crate) async fn run(client: &Client, socket: &Path) -> Result<()> {
    // The bundle can change while the dialog is open.
    let before = client.daemon_info().await?;
    let (binary, target) = bundled().await?;
    ensure!(
        matches!(offer(&before, &target), Offer::Reload),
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
                        && after.protocol == PROTOCOL
                        && after.version == target.version,
                    tr("daemon.reloadChanged")
                );
                let now = live(&next).await?;
                return verify_sessions(&sessions, &now);
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await?
}

fn verify_sessions(
    sessions: &HashMap<String, Option<u32>>,
    now: &HashMap<String, Option<u32>>,
) -> Result<()> {
    let missing: Vec<_> = sessions
        .iter()
        .filter(|(id, pid)| now.get(*id) != Some(pid))
        .map(|(id, _)| id.as_str())
        .collect();
    ensure!(
        missing.is_empty(),
        arg("daemon.reloadLost", "ids", missing.join(", "))
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_handover_needs_no_restart_permission() {
        let mut info = DaemonInfo {
            version: "0.6.73".into(),
            protocol: PROTOCOL,
            reload_state: Some(3),
            pid: Some(42),
            debug: None,
            identity: None,
            features: vec![],
        };
        let target = Target {
            version: VERSION.into(),
            handover: vec![2, 3],
        };
        assert!(matches!(offer(&info, &target), Offer::Reload));
        let sessions = HashMap::from([("pane".to_string(), Some(17))]);
        assert!(verify_sessions(&sessions, &sessions).is_ok());
        assert!(verify_sessions(&sessions, &HashMap::new()).is_err());
        assert!(
            verify_sessions(&sessions, &HashMap::from([("pane".to_string(), Some(18))])).is_err()
        );
        info.protocol += 1;
        assert!(matches!(offer(&info, &target), Offer::Restart));
        info.protocol = PROTOCOL;
        info.reload_state = Some(4);
        assert!(matches!(offer(&info, &target), Offer::Restart));
    }
}

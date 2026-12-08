//! `skiff inbox`: a Skipper reads its own notices from the ledger's outbox,
//! with no message typed into its pane. A Skipper that is busy, or whose
//! input box holds the person's draft, gets its notices here.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use skiff_core::session::SessionInfo;

use crate::args::InboxCmd;
use crate::ledger::{self, outbox};

/// The exit code of `--wait` when no notice came in time, as `skiff wait`'s.
const TIMEOUT: i32 = 1;

/// The Skipper that calls, from `$SKIFF_SESSION` and the live sessions: its
/// session, and the owner of its notices.
async fn caller(socket: &Path) -> Result<(SessionInfo, String)> {
    let Some(me) = std::env::var("SKIFF_SESSION").ok().filter(|s| !s.is_empty()) else {
        bail!("skiff inbox runs in a Skipper's session: this shell is outside Skiff");
    };
    let c = crate::connect(socket).await?;
    let all = c.list_sessions().await?;
    let Some(s) = all.into_iter().find(|s| s.id == me) else {
        bail!("skiff inbox: skiffd has no session {me}");
    };
    let owner = match &s.skipper {
        _ if s.coordinator => ledger::GRAND.to_string(),
        Some(scope) => scope.clone(),
        None => bail!("skiff inbox runs in a Skipper's session, and this session is not one"),
    };
    Ok((s, owner))
}

/// Runs `skiff inbox`. Exit codes: 0, or 1 when `--wait` ended with no notice.
pub async fn run(socket: &Path, cmd: Option<InboxCmd>, wait: Option<Option<f64>>) -> Result<i32> {
    if wait.is_some() && cmd.is_some() {
        bail!("--wait is for printing notices, and `inbox ack` does not wait. Run `skiff inbox ack ID` alone. Nothing changed");
    }
    let (me, owner) = caller(socket).await?;
    let file = ledger::path()?;
    if let Some(InboxCmd::Ack { ids }) = cmd {
        let Some(mut db) = outbox::open(&file)? else { bail!("no notice {}: there is no ledger yet", ids[0]) };
        let unknown = outbox::ack(&mut db, &owner, &ids)?;
        if !unknown.is_empty() {
            let list = unknown.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
            bail!("no open notice of yours has the id {list}. The other ids are processed");
        }
        return Ok(0);
    }
    let until = wait.map(|secs| crate::wait::timeout_for(secs, crate::wait::agent_caller()).map(|s| Instant::now() + Duration::from_secs_f64(s)));
    loop {
        let rows = match outbox::open(&file)? {
            Some(mut db) => {
                let rows = outbox::open_notices(&db, &owner)?;
                let queued: Vec<i64> = rows.iter().filter(|n| !n.delivered).map(|n| n.id).collect();
                outbox::delivered(&mut db, &owner, &queued, skiff_client::ledger::gen(&me))?;
                rows
            }
            None => Vec::new(),
        };
        for n in &rows {
            println!("notice {}: {}", n.id, n.text);
        }
        match until {
            _ if !rows.is_empty() => return Ok(0),
            None => {
                println!("no open notices");
                return Ok(0);
            }
            Some(Some(t)) if Instant::now() >= t => return Ok(TIMEOUT),
            Some(_) => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    }
}

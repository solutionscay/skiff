//! `skiff events --sub NAME` and `--from SEQ`: follow the daemon's event log.

use std::time::Duration;

use anyhow::{bail, Result};
use skiff_client::{Client, NO_LOG};
use skiff_core::events::{After, LogEvent, LogMessage, RESET};
use tokio::time::Instant;

use super::stdout_closed;
use crate::print;

fn line(e: &LogEvent, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(e)?);
        return Ok(());
    }
    let about = e.session.as_deref().map(print::short_id).or(e.task.as_deref()).unwrap_or("-");
    let data = if e.data.as_object().is_some_and(|o| o.is_empty()) || e.data.is_null() { String::new() } else { e.data.to_string() };
    print::table(&["", "", "", ""], &[vec![e.seq.to_string(), e.kind.clone(), about.to_string(), data]]);
    Ok(())
}

/// Prints each event after the cursor, oldest first, and then each new one.
/// With `sub`, the daemon keeps the cursor under that name: each line is
/// acknowledged after it is printed, so a start after a stop repeats at most
/// the line that was not acknowledged. `kinds`: only these print; the others
/// are acknowledged unprinted.
/// Exit codes: 0 when the timeout ends or stdout closes, 1 on an error or
/// when another consumer takes the name.
pub async fn follow(c: &Client, sub: Option<&str>, from: Option<u64>, kinds: &[String], json: bool, timeout: Option<f64>) -> Result<i32> {
    if !c.has_events().await? {
        bail!(NO_LOG);
    }
    let (opened, mut pages) = c.events_open(sub, from.map(After::Seq)).await?;
    if opened.state == RESET {
        if json {
            println!("{}", serde_json::json!({ "kind": "reset", "log": opened.log, "seq": opened.cursor }));
        } else {
            println!("reset: the cursor names no event of this log. Read the current state again. Following from {}", opened.cursor);
        }
    }
    let deadline = timeout.and_then(|t| Duration::try_from_secs_f64(t.max(0.0)).ok()).and_then(|d| Instant::now().checked_add(d));
    let mut closed = std::pin::pin!(stdout_closed());
    loop {
        let next = async {
            match deadline {
                Some(d) => tokio::time::timeout_at(d, pages.recv()).await.ok(),
                None => Some(pages.recv().await),
            }
        };
        let page = tokio::select! {
            p = next => p,
            () = &mut closed => return Ok(0),
        };
        match page {
            None => return Ok(0),
            Some(None) => bail!("skiffd closed the connection"),
            Some(Some(LogMessage::LogClosed { .. })) => match sub {
                Some(name) => bail!("another consumer follows {name} now, or the event log closed"),
                None => bail!("the event log closed"),
            },
            Some(Some(LogMessage::Log { events, .. })) => {
                for e in events {
                    if kinds.is_empty() || kinds.iter().any(|k| *k == e.kind) {
                        line(&e, json)?;
                    }
                    if let Some(name) = sub {
                        c.events_ack(name, e.seq).await?;
                    }
                }
            }
        }
    }
}

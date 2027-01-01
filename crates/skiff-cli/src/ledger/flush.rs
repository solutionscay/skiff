//! Explicit ledger flushes only. Disk cleanup and ordinary pruning do not end panes.
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, TransactionBehavior};
use serde::Serialize;
use skiff_client::ledger::{path, rows, session_of, Row};
use skiff_client::Client;
use skiff_core::{group::is_slot, session::SessionInfo, state::same_socket};

use super::read::{full_list, one, print_rows, tree};
use super::write::rows_word;
use crate::{print, sessions};

#[derive(Serialize)]
struct Pane {
    socket: PathBuf,
    pane: String,
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

/// The folder rule needs the original rows. Only end panes once the whole
/// selection has been removed, so siblings in this batch cannot hold each other.
pub(super) async fn remove(db: &mut Connection, socket: &Path, work: Vec<Row>, json: bool) -> Result<()> {
    let file = path()?;
    let folder = file.parent().context("the ledger has no folder")?;
    let dirs: Vec<_> = work.iter().filter_map(|r| r.work_dir.as_ref().map(PathBuf::from)).collect();
    let (out, stays) = if dirs.is_empty() {
        Default::default()
    } else {
        let all = full_list(socket).await;
        skiff_client::disk::flush_work(folder, &folder.join("cache"), &file, all.as_deref(), socket, &dirs)
    };

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for row in &work {
        let now = one(&tx, &row.uid)?;
        // Flushing its folder can close a done row selected by rm. A
        // previously closed work item must still have its original stamp.
        if now.id != row.id || now.owner != row.owner || now.parent != row.parent
            || (row.closed_at.is_some() && now.closed_at != row.closed_at)
            || now.state != row.state || now.pane_id != row.pane_id || now.socket != row.socket
        {
            bail!("{} changed during the flush. No rows removed", row.uid);
        }
        tx.execute("DELETE FROM tasks WHERE id = ?1", [row.id])?;
    }
    for row in &work {
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE parent = ?1)", [&row.uid], |r| r.get::<_, bool>(0))? {
            bail!("{} has new tasks. No rows removed", row.uid);
        }
    }
    tx.commit()?;

    let panes = end_panes(db, socket, &work).await?;
    let n = work.len();
    if json {
        return print::json(&serde_json::json!({
            "removed": n, "rows": work, "folders": out, "kept_folders": stays, "panes": panes
        }));
    }
    if out.files > 0 || out.rows > 0 {
        println!("flushed {} {}, {}", out.files, if out.files == 1 { "file" } else { "files" }, skiff_client::agent_folder::size(out.bytes));
    }
    for (d, why) in stays {
        println!("kept {}: {why}", d.display());
    }
    for e in out.errors {
        println!("kept: {e}");
    }
    print_rows(&tree(work), true);
    println!("removed {n} {}. Files outside the work folders stay", rows_word(n));
    for p in panes {
        let reason = p.reason.map(|s| format!(": {s}")).unwrap_or_default();
        println!("{} pane {} on {}{reason}", p.action, print::short_id(&p.pane), p.socket.display());
    }
    Ok(())
}

async fn sessions_on(socket: &Path) -> Result<(Client, Vec<SessionInfo>)> {
    let client = Client::connect(socket).await?;
    let all = client.list_sessions().await?;
    Ok((client, all))
}

async fn end_panes(db: &mut Connection, here: &Path, work: &[Row]) -> Result<Vec<Pane>> {
    let mut sockets = BTreeMap::<PathBuf, BTreeMap<&str, bool>>::new();
    for r in work {
        let Some(id) = r.pane_id.as_deref().filter(|id| !id.is_empty()) else { continue };
        let socket = r.socket.as_deref().map(Path::new).unwrap_or(here);
        let key = sockets.keys().find(|s| same_socket(s, socket)).cloned().unwrap_or_else(|| socket.to_owned());
        *sockets.entry(key).or_default().entry(id).or_default() |= r.is_handoff();
    }
    let mut results = Vec::new();
    for (socket, batch) in sockets {
        let (client, all) = match sessions_on(&socket).await {
            Ok(pair) => pair,
            Err(e) => {
                for id in batch.keys() {
                    results.push(Pane { socket: socket.clone(), pane: id.to_string(), action: "kept", reason: Some(e.to_string()) });
                }
                continue;
            }
        };
        let mut targets = BTreeMap::new();
        for (id, handoff) in batch {
            let Some(s) = session_of(&all, id) else { continue };
            *targets.entry(&s.id).or_insert(false) |= handoff || sessions::is_coordinator(s);
        }
        if targets.is_empty() {
            continue;
        }
        let groups = client.list_groups().await?;
        let mut ended = HashSet::new();
        for (id, skipper) in targets {
            let reason = if skipper {
                Some("Admiral or Skipper".to_owned())
            } else {
                // Exclude new assignments between the last check and the kill.
                // Old ledger rows can name a pane by a prefix of its full id.
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let held = rows(&tx, "WHERE pane_id <> '' AND instr(?1, pane_id) = 1 AND (state <> 'done' OR flushed_at IS NULL)", Some(id))?;
                if let Some(r) = held.iter().find(|r| r.socket_other_than(&socket).is_none()) {
                    Some(format!("task {} remains", r.uid))
                } else {
                    match client.kill(id).await {
                        Ok(()) => {
                            ended.insert(id.clone());
                            None
                        }
                        Err(e) if e.to_string().starts_with("no such session:") => continue,
                        Err(e) => Some(e.to_string()),
                    }
                }
            };
            results.push(Pane {
                socket: socket.clone(), pane: id.clone(),
                action: if reason.is_some() { "kept" } else { "ended" }, reason,
            });
        }
        // skiffd replaces the last member with a slot. Leave unrelated empty
        // groups alone and recheck the membership after the kills.
        let touched: HashSet<_> = groups.iter()
            .filter(|g| g.layout.sessions().iter().any(|id| ended.contains(id)))
            .map(|g| &g.id).collect();
        if !touched.is_empty() {
            for g in client.list_groups().await? {
                if touched.contains(&g.id) && g.layout.sessions().iter().all(|id| is_slot(id)) {
                    client.delete_group(&g.id).await?;
                }
            }
        }
    }
    Ok(results)
}

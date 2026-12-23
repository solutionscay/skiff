//! The message queue's side of the CLI (#376): `skiff send` to a busy
//! session, and `skiff queue`. skiffd holds the line and sends from it.

use std::io::Read;

use anyhow::{bail, Context, Result};
use skiff_client::Client;
use skiff_core::{protocol::FEATURE_QUEUE, session::{QueueOp, SessionInfo}};

use super::{interrupt, send};
use crate::{print, resolve};

/// How `send` treats a session with an open turn.
#[derive(Clone, Copy, PartialEq)]
pub enum Busy {
    /// The message joins the line, if the session's program reports its state.
    Queue,
    /// Exit 4, as before the queue.
    Refuse,
    /// Stop the turn as `skiff interrupt` does, then send.
    Interrupt,
}

/// `skiff send`. A session with no open turn gets the plain send. With one
/// open, `busy` decides. Only a send with `--enter`, and without `--raw` and
/// `--shell`, can join the line.
///
/// `queued`: skiffd's delivery of a queued message, with its recipient.
/// [`unfit`] reads the same list as the send, whose input count guards the paste.
pub async fn send_or_queue(c: &Client, arg: &str, o: send::Send<'_>, busy: Busy, queued: Option<&[String]>) -> Result<i32> {
    let all = c.list_sessions().await?;
    let s = resolve::session(&all, arg)?;
    if let Some((code, why)) = queued.and_then(|to| unfit(s, to, skiff_core::session::now_ms())) {
        eprintln!("skiff: {why}");
        return Ok(code);
    }
    let here = std::env::var("SKIFF_SESSION").ok().filter(|h| !h.is_empty());
    let open = send::refusal(s, here.as_deref(), o.shell, None).is_some_and(|(code, _)| code == 4);
    if !open || busy == Busy::Refuse {
        return send::send_to(c, s, o).await;
    }
    if busy == Busy::Interrupt {
        // A send that would be refused stops nothing.
        if let Some((code, msg)) = send::refusal_after_stop(s, o.shell) {
            eprintln!("skiff: {msg}");
            return Ok(code);
        }
        let code = interrupt::stop_turn(c, s).await?;
        if code != 0 {
            eprintln!("skiff: the turn did not stop. Nothing was sent.");
            return Ok(code);
        }
        if let Some(text) = interrupt::box_text(c, s).await? {
            eprintln!("skiff: the turn stopped, but the input box holds text ({} characters). A paste would join it. Nothing was sent. Check its pane.", text.chars().count());
            if let Err(e) = c.needs_you(&s.id, interrupt::CAUSE_BOX).await {
                eprintln!("skiff: cannot set the session to need you: {e:#}");
            }
            return Ok(interrupt::NOT_STOPPED);
        }
        let all = c.list_sessions().await?;
        let Some(s) = all.iter().find(|x| x.id == s.id) else { bail!("the session closed") };
        return send::send_to(c, s, o).await;
    }
    let reports = s.program_status.as_ref().is_some_and(|p| !p.ended);
    let plain = o.enter && !o.raw && !o.shell;
    if !plain || !reports || !c.daemon_info().await?.features.iter().any(|f| f == FEATURE_QUEUE) {
        return send::send_to(c, s, o).await;
    }
    let mut text = if o.stdin && o.text == ["-"] {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf).context("read stdin")?;
        buf
    } else {
        o.text.join(" ")
    };
    text.truncate(text.trim_end_matches(['\r', '\n']).len());
    if text.is_empty() {
        bail!("no text to send");
    }
    let (messages, _, _) = c.queue(&s.id, QueueOp::Add { text, by: here }).await?;
    println!("queued: {} in line", messages.len());
    Ok(0)
}

/// Why a queued message for the program `to` (its foreground name and the
/// name it reported, "" for none) must not go to `s` now, as an exit code of
/// `send` and words. Exit 4 and 9: skiffd tries again. Exit 5: the line waits.
fn unfit(s: &SessionInfo, to: &[String], now: u64) -> Option<(i32, String)> {
    let live = s.program_status.as_ref().filter(|p| !p.ended);
    let front = s.foreground_program.as_deref().unwrap_or("");
    if [front, live.and_then(|p| p.app.as_deref()).unwrap_or("")] != to {
        return Some((5, "another program is in front. Nothing was typed".into()));
    }
    if live.is_some_and(|p| p.state == "working") {
        return Some((4, "the program reports work. Nothing was typed".into()));
    }
    if s.draft {
        return Some((9, "the person has a draft. Nothing was typed".into()));
    }
    let typed = s.last_person_input_at.is_some_and(|t| now.saturating_sub(t) < 5000);
    typed.then(|| (9, "the person typed in the last 5 seconds. Nothing was typed".into()))
}

/// `skiff queue S`, `queue rm S N`, `queue clear S` and `queue next S`.
/// `next` returns the exit code of its send.
pub async fn queue(c: &Client, arg: &str, op: QueueOp, json: bool) -> Result<i32> {
    let all = c.list_sessions().await?;
    let s = resolve::session(&all, arg)?;
    let (messages, wait, sent) = c.queue(&s.id, op).await?;
    if let Some((code, said)) = &sent {
        if *code != 0 {
            eprintln!("skiff: {said}");
            return Ok(*code);
        }
    }
    if json {
        print::json(&serde_json::json!({ "messages": messages, "wait": wait }))?;
        return Ok(0);
    }
    let name = |id: &String| all.iter().find(|x| &x.id == id).map_or_else(|| print::short_id(id).to_string(), |x| resolve::display_name(x).to_string());
    let rows: Vec<Vec<String>> = messages
        .iter()
        .map(|m| {
            let line = m.text.lines().next().unwrap_or_default();
            let text = match line.char_indices().nth(72) {
                Some((i, _)) => format!("{}…", &line[..i]),
                None => line.to_string(),
            };
            vec![m.id.to_string(), m.state.clone(), m.by.as_ref().map_or_else(|| "person".to_string(), name), text]
        })
        .collect();
    if rows.is_empty() {
        println!("No message waits.");
    } else {
        print::table(&["N", "STATE", "FROM", "TEXT"], &rows);
    }
    if let Some(why) = wait {
        println!("The line waits: {why}.");
    }
    Ok(0)
}

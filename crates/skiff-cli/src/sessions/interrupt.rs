//! `skiff interrupt` (#356): stop the open turn of a known agent and keep
//! its session. One key, confirmed by skiffd's turn record, never a second
//! key and never a kill.

use std::time::Duration;

use anyhow::Result;
use skiff_client::Client;
use skiff_core::session::{Gate, SessionInfo, SessionState};

use super::send::{is_agent, refused, waiting_msg};
use crate::{print, resolve};

/// The interrupt key of `agent`, one press: Esc, but Ctrl-C for Grok and
/// Hermes. Claude Code, Codex, Antigravity, Kimi and pi end the turn on Esc.
/// Ctrl-C is also their quit key: if the turn ends before the key arrives,
/// it can start an exit, and an Esc on an idle agent does no harm. Grok
/// ignores Esc while it works and shows "Ctrl+c:cancel"; Ctrl-C does not
/// quit it (Ctrl+Q does). Hermes' default CLI ignores Esc mid-turn; one
/// Ctrl-C interrupts it, but one Ctrl-C on its idle, empty prompt quits.
pub fn key(agent: &str) -> &'static [u8] {
    match agent {
        "grok" | "hermes" => b"\x03",
        _ => b"\x1b",
    }
}

/// The exit code when the turn did not end in [`STOP_WAIT`] after the key.
pub const NOT_STOPPED: i32 = 12;
/// The exit code when no turn is open: nothing to stop, nothing typed.
pub const NO_TURN_OPEN: i32 = 2;

/// The pane's waiting cause when the turn did not end. It starts with
/// [`skiff_core::protocol::SEND_NOT_CONFIRMED`], so `skiff unblock` ends it.
pub const CAUSE: &str = "send not confirmed: interrupt";
/// The pane's waiting cause when the turn stopped, but the agent put text
/// back in its input box: a paste now would join it.
pub const CAUSE_BOX: &str = "send not confirmed: interrupt (the input box holds text)";

/// How long the turn has to end after the key. With no report from the
/// program, skiffd closes a turn after 3 seconds with no output.
const STOP_WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(250);

/// Why `interrupt` must not press the key in `s`, as an exit code and a
/// message. `here` is `SKIFF_SESSION`.
pub(crate) fn refusal(s: &SessionInfo, here: Option<&str>) -> Option<(i32, String)> {
    let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
    if here.is_some_and(|h| h == s.id) {
        return Some((7, format!("{who} is your own session. Interrupt another session.")));
    }
    if s.state == SessionState::Done {
        return Some((6, format!("{who} is done. Its program exited.")));
    }
    if s.state == SessionState::Waiting {
        return Some((3, waiting_msg(&resolve::display_name(s), &s.id, s.waiting_cause.as_deref())));
    }
    if !is_agent(s) {
        let prog = s.foreground_program.as_deref().unwrap_or("no program");
        return Some((5, format!("{who} has {prog} in front, not a known agent. Skiff knows no interrupt key for it. Nothing was typed.")));
    }
    if !s.turn.open {
        return Some((NO_TURN_OPEN, format!("{who} has no open turn. Nothing was typed.")));
    }
    None
}

/// Presses the interrupt key once in the working agent `s`, then waits for skiffd to
/// close its turn. Returns the exit code: 0 when the turn ended, a refusal's
/// code, or [`NOT_STOPPED`], which sets the pane to need the person.
pub async fn stop_turn(c: &Client, s: &SessionInfo) -> Result<i32> {
    let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
    let here = std::env::var("SKIFF_SESSION").ok();
    if let Some((code, msg)) = refusal(s, here.as_deref()) {
        eprintln!("skiff: {msg}");
        return Ok(code);
    }
    // skiffd checks again as it types: no prompt waits, no input came since.
    if let Some(why) = c.submit_gated(&s.id, key(s.foreground_program.as_deref().unwrap_or("")).to_vec(), false, false, s.input_gen, Gate::NoPrompt).await? {
        let (code, msg) = refused(s, &why);
        eprintln!("skiff: {msg}");
        return Ok(code);
    }
    let deadline = tokio::time::Instant::now() + STOP_WAIT;
    loop {
        tokio::time::sleep(POLL).await;
        let all = c.list_sessions().await?;
        let Some(now) = all.iter().find(|x| x.id == s.id) else {
            crate::ledger::say(&format!("{who}: the session closed."));
            return Ok(0);
        };
        if !now.turn.open || now.state == SessionState::Done {
            let end = now.turn.end.as_deref().filter(|_| now.turn.seq > s.turn.seq).unwrap_or("closed");
            crate::ledger::say(&format!("{who}: the turn stopped (end: {end}). The session runs."));
            return Ok(0);
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
    }
    // Never a second key: a second Esc can open a menu or rewind, a second Ctrl-C can quit.
    eprintln!("skiff: {who}: the interrupt key was pressed, but the turn did not end in {} seconds. Check its pane.", STOP_WAIT.as_secs());
    if let Err(e) = c.needs_you(&s.id, CAUSE).await {
        eprintln!("skiff: cannot set {who} to need you: {e:#}");
    }
    crate::watch::desktop_notify(&format!("{who} needs you"), "Interrupt not confirmed. Check its pane.");
    Ok(NOT_STOPPED)
}

/// The text in the input box of the agent `s` now, with the dim hint
/// `peek` hides left out. `None`: no text, or no box Skiff can find. An
/// agent stopped before it printed can put the stopped message back there
/// (Claude Code does).
pub async fn box_text(c: &Client, s: &SessionInfo) -> Result<Option<String>> {
    let agent = s.foreground_program.as_deref().unwrap_or("");
    let (data, cols, rows) = crate::peek::snapshot(c, &s.id).await?;
    let Some(range) = crate::watch::input_box_rows(&crate::watch::rows_of(&data, cols, rows), agent) else { return Ok(None) };
    let shown = crate::peek::render(&data, cols, rows, None, Some(agent));
    let text = shown.get(range).unwrap_or_default().iter().map(|r| r.trim_start_matches(|ch: char| ch.is_whitespace() || "❯›>│".contains(ch)).trim_end_matches(|ch: char| ch.is_whitespace() || ch == '│')).collect::<Vec<_>>().join(" ");
    let text = text.trim();
    Ok((!text.is_empty()).then(|| text.to_string()))
}

/// `skiff interrupt S`: stops the turn, then closes the caller's open tasks
/// in that pane as done, outcome interrupted.
pub async fn interrupt(c: &Client, socket: &std::path::Path, arg: &str, person: bool) -> Result<i32> {
    let all = c.list_sessions().await?;
    let s = resolve::session(&all, arg)?.clone();
    let code = stop_turn(c, &s).await?;
    if code == 0 {
        if let Ok(Some(text)) = box_text(c, &s).await {
            println!("Its input box holds text: {}", short(&text));
        }
        crate::ledger::interrupted(socket, &s, person).await?;
    }
    Ok(code)
}

/// At most 80 characters of `text`, for one line.
fn short(text: &str) -> String {
    match text.char_indices().nth(80) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

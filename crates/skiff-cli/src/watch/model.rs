//! The watch vocabulary: the options, what a pane is now, a fact to tell and the message that carries facts.

use skiff_core::session::{SessionInfo, SessionState};

use crate::print;

pub struct Options {
    /// The Skiff agent's session.
    pub skipper: String,
    pub notify: bool,
}

/// What a ledger pane is now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Now {
    Working,
    Waiting,
    Idle,
    /// The program, or the agent in front of the launch shell, ended.
    Exit,
    Gone,
}

impl Now {
    pub(super) fn of(s: Option<&SessionInfo>) -> Now {
        let Some(s) = s else { return Now::Gone };
        match s.state {
            SessionState::Done => Now::Exit,
            _ if s.agent_exit.is_some() => Now::Exit,
            SessionState::Working => Now::Working,
            SessionState::Waiting => Now::Waiting,
            SessionState::Idle => Now::Idle,
        }
    }
}

/// One thing that is true now and that a Skipper must hear once: a row of
/// the outbox (see [`skiff_client::ledger::OUTBOX`]). It is read from the
/// ledger and the session list alone, so every read gives the same facts.
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    /// The fact's name, the same at every read while it is true. It holds
    /// what makes the fact new: a pane's generation and turn number, a uid.
    pub key: String,
    /// The sentence the Skipper reads: what happened and what to do.
    pub text: String,
    /// The hand-off whose report this fact is: its delivery is recorded.
    pub report: Option<String>,
}

impl Fact {
    pub(super) fn new(key: String, text: String) -> Fact {
        Fact { key, text, report: None }
    }
}

/// "pane NAME 1a2b3c4d", or "pane 1a2b3c4d" for one with no name.
pub(super) fn pane(name: &str, id: &str) -> String {
    if name.is_empty() {
        format!("pane {}", print::short_id(id))
    } else {
        format!("pane {name} {}", print::short_id(id))
    }
}

/// "task a" or "tasks a, b", and its verb.
pub(super) fn tasks(uids: &[String]) -> (String, &'static str) {
    match uids {
        [one] => (format!("task {one}"), "is"),
        many => (format!("tasks {}", many.join(", ")), "are"),
    }
}

/// The sentence for a Skipper that exited, restarted or waits with
/// hand-offs at work. The person or the next hand-off starts the Skipper,
/// not the agent that reads this; the start moves the hand-offs back to
/// pending. Only the person answers a wait.
pub(super) fn skipper_line(name: &str, phrase: &str, waits: bool, scope: &str, handoffs: &[String]) -> String {
    let open = match handoffs {
        [] => String::new(),
        [one] => format!(": hand-off {one} is open"),
        many => format!(": hand-offs {} are open", many.join(", ")),
    };
    if waits {
        return format!("The {name} {phrase}{open}. Tell the person it needs them in its pane.");
    }
    let quote = |n: &str| if n.contains(char::is_whitespace) { format!("\"{n}\"") } else { n.to_string() };
    let start = match skiff_client::skipper::scope_fleet(scope) {
        Some(f) => format!("--fleet {}", quote(f)),
        None => format!("--project {}", quote(scope)),
    };
    let send = match handoffs {
        [one] => format!("resend it with skiff ledger send {one} --enter"),
        _ => "resend each with skiff ledger send <uid> --enter".to_string(),
    };
    format!("The {name} {phrase}{open}. Tell the person. Do not start it: the person does, with skiff skipper {start}, or your next hand-off does. After that, {send}.")
}

/// A message holds at most this many lines and bytes. The rows past it
/// wait for the next message.
pub(super) const MAX_LINES: usize = 32;
pub(super) const MAX_BYTES: usize = 4096;

/// The one message for the notices of a Skipper, and how many of `new` and
/// of `again` it carries. `new`: the rows that wait, oldest first, each with
/// its notice id. `again`: the delivered rows that are not processed and are
/// due again; they go under "Still open". One row gives one line, `[watch]
/// text`. More give a `[watch]` line and a bullet each. Each ends with its
/// notice id, which `skiff inbox ack` takes. A control character in a name,
/// a path or a note shows as an escape, so it never adds a line or a key.
pub fn message(new: &[(i64, &str)], again: &[(i64, &str)]) -> (String, usize, usize) {
    let line = |(id, t): &(i64, &str)| format!("{} (notice {id})", escape(t));
    match (new, again) {
        ([one], []) => return (format!("[watch] {}", line(one)), 1, 0),
        ([], [one]) => return (format!("[watch] Still open: {}", line(one)), 0, 1),
        _ => {}
    }
    let mut out = String::from("[watch]");
    let mut lines = 1;
    let mut took = [0, 0];
    for (i, rows) in [new, again].into_iter().enumerate() {
        for row in rows {
            let t = line(row);
            // A head line comes with the first row under it.
            let head = usize::from(i == 1 && took[1] == 0);
            // The first row always goes, however long: it would wait for ever.
            if took[0] + took[1] > 0 && (lines + head + 1 > MAX_LINES || out.len() + 3 + t.len() + head * 12 > MAX_BYTES) {
                return (out, took[0], took[1]);
            }
            if head == 1 {
                out.push_str("\nStill open:");
            }
            out.push_str("\n- ");
            out.push_str(&t);
            lines += head + 1;
            took[i] += 1;
        }
    }
    (out, took[0], took[1])
}

/// Control characters as visible escapes.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

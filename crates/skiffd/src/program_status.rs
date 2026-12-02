//! OSC 7501, the Program Status Protocol (rev 0.4): a program reports its
//! own state to the terminal, `ESC ] 7501 ; state=working:app=codex ST`.
//! The emulator hands each body here (see `screen::Signals`); this module
//! reads it and keeps the records. It needs no PTY, so tests drive it alone.
//!
//! Where this reader differs from the spec, on purpose:
//! - `msg` and `title` with a control character are cleaned, not discarded:
//!   a report that a program is blocked must not be lost to its message.
//! - A `msg` or `title` that is not base64 is dropped; the report stays.
//! - A decoded `msg` or `title` over its limit is cut, not discarded.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use skiff_core::session::{ProgramChild, ProgramStatus, SessionState};

/// The reply to the probe `OSC 7501 ; ?`. With no lists it means every state
/// and kind of rev 0.4, which is what skiffd reads. ST, whatever ended the
/// probe: the spec's form.
pub const PROBE_REPLY: &[u8] = b"\x1b]7501;?\x1b\\";

/// A whole sequence over this is discarded. The body is the sequence less
/// `ESC ] 7501 ;` and the two bytes of ST.
const MAX_REPORT: usize = 4096;
const MAX_BODY: usize = MAX_REPORT - 8;
const MAX_KEY: usize = 16;
/// Limits on the decoded text; the encoded forms are cut at 4/3 of these.
const MAX_MSG: usize = 2048;
const MAX_TITLE: usize = 192;
const MAX_APP: usize = 32;
const MAX_ID: usize = 128;
const MAX_ID_SEGMENT: usize = 32;
const MAX_ID_DEPTH: usize = 8;
/// Records kept per session. A new one past this drops the least recently
/// updated. The spec's cap; it asks terminals for at least 64.
pub const MAX_RECORDS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Idle,
    Working,
    Blocked,
    Done,
    Error,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Working => "working",
            State::Blocked => "blocked",
            State::Done => "done",
            State::Error => "error",
        }
    }
}

/// What a blocked program waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Permission,
    Question,
    Auth,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Permission => "permission",
            Kind::Question => "question",
            Kind::Auth => "auth",
        }
    }
}

/// One record: what the last report for its id said. A report replaces its
/// record whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub state: State,
    pub kind: Option<Kind>,
    pub msg: Option<String>,
    pub title: Option<String>,
    pub progress: Option<u8>,
    pub app: Option<String>,
}

impl Record {
    pub fn view(&self) -> ProgramStatus {
        ProgramStatus {
            state: self.state.name().into(),
            kind: self.kind.map(|k| k.name().into()),
            msg: self.msg.clone(),
            title: self.title.clone(),
            progress: self.progress,
            app: self.app.clone(),
            stalled: false,
            ended: false,
            children: Vec::new(),
        }
    }
}

/// One OSC 7501 body, read.
#[derive(Debug, PartialEq, Eq)]
pub enum Report {
    /// `?`: the program asks whether the terminal reads reports.
    Probe,
    /// `id` is `None` for the root record.
    Set { id: Option<String>, record: Record },
    /// `state=clear`: the record and those under it, or every record with no id.
    Clear { id: Option<String> },
}

/// Reads one body. `None` when the spec says to ignore the report: no state
/// or an unknown one, a bad id, a key over its size, or a report over its
/// size.
pub fn parse(body: &[u8]) -> Option<Report> {
    if is_probe(body) {
        return Some(Report::Probe);
    }
    if body.len() > MAX_BODY {
        return None;
    }
    let (mut state, mut kind, mut msg, mut title, mut progress, mut app, mut id) =
        (None, None, None, None, None, None, None);
    for pair in body.split(|&b| b == b':') {
        let Some(eq) = pair.iter().position(|&b| b == b'=') else {
            continue;
        };
        let (key, value) = (pair[..eq].trim_ascii(), pair[eq + 1..].trim_ascii());
        // A bad id must not turn a child's report into the root's.
        if key == b"id" && !value.iter().all(|&b| value_byte(b)) {
            return None;
        }
        // A key over its limit breaks a limit: the report goes whole.
        if key.len() > MAX_KEY {
            return None;
        }
        // A pair with a bad key or value is skipped; the rest still counts.
        if key.is_empty()
            || !key.iter().all(u8::is_ascii_lowercase)
            || !value.iter().all(|&b| value_byte(b))
        {
            continue;
        }
        // Checked above: ASCII only.
        let value = std::str::from_utf8(value).unwrap_or_default();
        // A key that repeats: the last value wins.
        match key {
            b"state" => state = Some(value),
            b"kind" => kind = Some(value),
            b"msg" => msg = Some(value),
            b"title" => title = Some(value),
            b"progress" => progress = Some(value),
            b"app" => app = Some(value),
            b"id" => id = Some(value),
            _ => {}
        }
    }
    let id = match id {
        Some(id) => Some(valid_id(id)?.to_string()),
        None => None,
    };
    let state = match state? {
        "clear" => return Some(Report::Clear { id }),
        "idle" => State::Idle,
        "working" => State::Working,
        "blocked" => State::Blocked,
        "done" => State::Done,
        "error" => State::Error,
        _ => return None,
    };
    let kind = kind
        .filter(|_| state == State::Blocked)
        .and_then(|k| match k {
            "permission" => Some(Kind::Permission),
            "question" => Some(Kind::Question),
            "auth" => Some(Kind::Auth),
            _ => None,
        });
    let progress = progress
        .filter(|p| {
            matches!(state, State::Working | State::Blocked)
                && !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
        })
        .and_then(|p| p.parse::<u8>().ok())
        .filter(|p| *p <= 100);
    let record = Record {
        state,
        kind,
        msg: msg.and_then(|m| text(m, MAX_MSG)),
        title: title.and_then(|t| text(t, MAX_TITLE)),
        progress,
        app: app.filter(|a| segment(a, MAX_APP)).map(str::to_string),
    };
    Some(Report::Set { id, record })
}

/// The body of the probe, `OSC 7501 ; ? ST`.
pub fn is_probe(body: &[u8]) -> bool {
    body == b"?" || body.starts_with(b"?:")
}

/// The bytes a value may hold: `[A-Za-z0-9_.,+/=-]`.
fn value_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b)
}

/// A hierarchical id, `a/b/c`: at most 8 segments of `[A-Za-z0-9_.+-]{1,32}`
/// and 128 bytes in all.
fn valid_id(id: &str) -> Option<&str> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID
        && id.split('/').count() <= MAX_ID_DEPTH
        && id.split('/').all(|s| segment(s, MAX_ID_SEGMENT));
    ok.then_some(id)
}

/// `[A-Za-z0-9_.+-]{1,max}`: an id segment, or an `app`.
fn segment(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
}

/// Decodes a base64 text field into plain text for display: control
/// characters go (a line break or tab becomes a space), and so do the
/// characters that reorder or hide text. Cut to `max` bytes. `None` when it
/// is not base64 or nothing is left.
fn text(encoded: &str, max: usize) -> Option<String> {
    // Enough to decode `max` bytes; more is cut before decoding.
    let room = (max / 3 + 1) * 4;
    let encoded = if encoded.len() > room {
        &encoded[..room]
    } else {
        encoded
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .or_else(|_| {
            base64::engine::general_purpose::STANDARD_NO_PAD.decode(encoded.trim_end_matches('='))
        })
        .ok()?;
    let mut out = String::with_capacity(bytes.len().min(max));
    for c in String::from_utf8_lossy(&bytes).chars() {
        let c = match c {
            '\n' | '\r' | '\t' => ' ',
            c if c.is_control() || hidden(c) => continue,
            c => c,
        };
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Bidi controls and zero-width characters: they can make text read as
/// something other than what it is.
fn hidden(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// The session state while the root record is `claim`, from `now`. A live
/// root record decides it: `working` is working, `blocked` is waiting, and
/// `idle`, `done` and `error` are idle. With none, the screen rules and the
/// idle timer decide again from here; a prompt the reports kept up is gone
/// with them, so waiting becomes working until those rules say otherwise.
pub fn session_state(claim: Option<State>, current: SessionState) -> SessionState {
    match claim {
        Some(State::Working) => SessionState::Working,
        Some(State::Blocked) => SessionState::Waiting,
        Some(State::Idle | State::Done | State::Error) => SessionState::Idle,
        None if current == SessionState::Waiting => SessionState::Working,
        None => current,
    }
}

/// How a turn ended, as [`skiff_core::session::Turn::end`] names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Done,
    Error,
    /// The report went from `working` back to `idle`.
    Stopped,
    /// No report: the output went quiet.
    Quiet,
}

impl End {
    pub fn name(self) -> &'static str {
        match self {
            End::Done => "done",
            End::Error => "error",
            End::Stopped => "stopped",
            End::Quiet => "quiet",
        }
    }
}

/// What one step of the reports did to the program's turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnStep {
    None,
    Opened,
    /// The turn closed. `Some`: it counts as a turn that ended, a result to
    /// read. `None`: the program stopped with nothing to read.
    Closed(Option<End>),
}

impl TurnStep {
    /// The step ended a turn that counts.
    pub fn ended(self) -> bool {
        matches!(self, TurnStep::Closed(Some(_)))
    }
}

/// The turns of a program that reports its state: the one rule that opens
/// and closes them. See [`skiff_core::session::Turn`] for what a client reads.
///
/// Some programs never say `done` (OpenCode 2.2.5 ends a turn with `idle`),
/// and one that does says `idle`, not `done`, for a turn the user
/// interrupted (Claude Code, Codex, Grok, Antigravity on Esc). So `working`
/// back to `idle` closes a turn as well.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turns {
    /// The input count when the program last went idle or ended a turn, or
    /// first reported.
    idle_input: Option<u64>,
    /// The current working stretch: when it began (Unix ms) and the output
    /// count then. None for work that resumed after a prompt.
    working: Option<(u64, u64)>,
    /// A turn is open.
    #[serde(default)]
    open: bool,
    /// The last close was a `done` or `error`: work with no input after it
    /// is background work.
    #[serde(default)]
    after_done: bool,
}

impl Turns {
    /// Steps from the root state `old` to `new` at `now` (Unix ms), with
    /// the session's input and output counts.
    ///
    /// Opens a turn when the program says `working` and none is open. Not
    /// after a `done` or `error` with no input since: that is work the
    /// program left running (Claude Code's "1 shell still running"). Input
    /// that comes during such work opens the turn at the next report.
    ///
    /// Closes it, as a turn that counts:
    /// - with `done` or `error` that was not already said, open turn or not;
    /// - with `working` back to `idle`, when the stretch lasted at least
    ///   [`crate::session::MIN_TURN_MS`], printed, and followed the user's
    ///   input since the program was last idle or ended a turn.
    ///
    /// Closes it with nothing to read: a prompt turned down (`blocked` to
    /// `idle`, or back through `working`), the program's own startup work,
    /// and the end of its reports.
    pub fn step(&mut self, old: Option<State>, new: Option<State>, now: u64, input: u64, output: u64) -> TurnStep {
        let idle_input = *self.idle_input.get_or_insert(input);
        let mut step = TurnStep::None;
        match new {
            Some(State::Done | State::Error) if old != new => {
                step = TurnStep::Closed(Some(if new == Some(State::Done) { End::Done } else { End::Error }));
                self.open = false;
                self.after_done = true;
            }
            Some(State::Done | State::Error) => {}
            Some(State::Idle) => {
                let counts = old == Some(State::Working)
                    && self.working.is_some_and(|(at, out)| {
                        now.saturating_sub(at) >= crate::session::MIN_TURN_MS && output > out && input > idle_input
                    });
                if counts {
                    step = TurnStep::Closed(Some(End::Stopped));
                } else if self.open {
                    step = TurnStep::Closed(None);
                }
                self.open = false;
                self.after_done = false;
            }
            Some(State::Working) => {
                let background = self.after_done && input == idle_input;
                if !self.open && !background {
                    self.open = true;
                    step = TurnStep::Opened;
                }
            }
            Some(State::Blocked) => {}
            None => {
                if self.open {
                    step = TurnStep::Closed(None);
                }
                self.open = false;
            }
        }
        // Work that resumes after a prompt is the prompt's answer: a denial
        // goes back to idle through it, and ends no turn.
        if new == Some(State::Working) && old != new {
            self.working = (old != Some(State::Blocked)).then_some((now, output));
        } else if new != Some(State::Working) {
            self.working = None;
        }
        if matches!(new, Some(State::Idle | State::Done | State::Error)) {
            self.idle_input = Some(input);
        }
        step
    }
}

/// A session's records, least recently updated first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Records {
    /// By id; `""` is the root record.
    list: Vec<(String, Record)>,
    /// The process group in front of the PTY when they were reported. 0:
    /// not known. Reports from another group are another program's.
    #[serde(default)]
    pub group: u32,
    /// What its reports said about its turns. Goes with its program.
    #[serde(default)]
    pub turns: Turns,
}

impl Records {
    /// Applies a report. A probe changes nothing.
    pub fn apply(&mut self, report: Report) {
        match report {
            Report::Probe => {}
            Report::Set { id, record } => {
                let id = id.unwrap_or_default();
                self.list.retain(|(k, _)| *k != id);
                self.list.push((id, record));
                if self.list.len() > MAX_RECORDS {
                    self.list.remove(0);
                }
            }
            Report::Clear { id: None } => self.list.clear(),
            Report::Clear { id: Some(id) } => {
                let under = format!("{id}/");
                self.list
                    .retain(|(k, _)| *k != id && !k.starts_with(&under));
            }
        }
    }

    /// The root record: the report with no id. It speaks for the program.
    pub fn root(&self) -> Option<&Record> {
        self.get("")
    }

    pub fn get(&self, id: &str) -> Option<&Record> {
        self.list.iter().find(|(k, _)| k == id).map(|(_, r)| r)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// A new shell prompt began (OSC 133;A): the `working` and `blocked`
    /// records go, for every id. `idle`, `done` and `error` stay.
    pub fn finish(&mut self) {
        self.list
            .retain(|(_, r)| !matches!(r.state, State::Working | State::Blocked));
    }

    /// The root record with the others under it, by id. `None` with no root:
    /// only the root speaks for the program.
    pub fn view(&self) -> Option<ProgramStatus> {
        let mut view = self.root()?.view();
        let mut children: Vec<_> = self
            .list
            .iter()
            .filter(|(id, _)| !id.is_empty())
            .map(|(id, r)| ProgramChild {
                id: id.clone(),
                state: r.state.name().into(),
                kind: r.kind.map(|k| k.name().into()),
                msg: r.msg.clone(),
                title: r.title.clone(),
                progress: r.progress,
            })
            .collect();
        children.sort_by(|a, b| a.id.cmp(&b.id));
        view.children = children;
        Some(view)
    }

    /// What is left to show once the program has left: a root `done` or
    /// `error`, marked ended, with the children that are `done` or `error`.
    /// The records are cleared.
    pub fn end(&mut self) -> Option<ProgramStatus> {
        self.list
            .retain(|(_, r)| matches!(r.state, State::Done | State::Error));
        let kept = self.view().map(|v| ProgramStatus { ended: true, ..v });
        self.clear();
        self.turns = Turns::default();
        kept
    }

    /// Only the result of the root changes from `old`: its msg, title or
    /// progress, or a child's. Such a change may wait a moment to be sent.
    pub fn minor_change(old: &ProgramStatus, new: &ProgramStatus) -> bool {
        let key = |p: &ProgramStatus| {
            (
                p.state.clone(),
                p.kind.clone(),
                p.app.clone(),
                p.ended,
                p.stalled,
                p.children
                    .iter()
                    .map(|c| (c.id.clone(), c.state.clone(), c.kind.clone()))
                    .collect::<Vec<_>>(),
            )
        };
        key(old) == key(new)
    }
}

#[cfg(test)]
mod tests;

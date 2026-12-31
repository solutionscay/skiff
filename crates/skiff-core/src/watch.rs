//! The session checks before a watcher can deliver a message.
use crate::session::{Role, SessionInfo, SessionState};

pub const QUIET_MS: u64 = 5_000;

pub fn recent_input(s: &SessionInfo, now: u64) -> bool {
    s.last_person_input_at.is_some_and(|t| now.saturating_sub(t) < QUIET_MS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Working,
    Waiting,
    Exited,
    OpenTurn,
    Foreground,
    Draft,
    RecentInput,
}

/// In delivery order. The watcher checks time at send. A remote view uses
/// the Host's published quiet period so clock differences cannot clear it.
pub fn hold(s: &SessionInfo, recent: bool) -> Option<Hold> {
    match s.state {
        SessionState::Working => Some(Hold::Working),
        SessionState::Waiting => Some(Hold::Waiting),
        SessionState::Done => Some(Hold::Exited),
        SessionState::Idle if s.turn.open => Some(Hold::OpenTurn),
        SessionState::Idle if !takes_text(s) => Some(Hold::Foreground),
        SessionState::Idle if s.draft => Some(Hold::Draft),
        SessionState::Idle if recent => Some(Hold::RecentInput),
        SessionState::Idle => None,
    }
}

pub const SHELLS: [&str; 9] = ["bash", "zsh", "fish", "sh", "dash", "ksh", "tcsh", "csh", "nu"];

/// A program's file name. A login shell's leading `-` is dropped.
pub fn basename(p: &str) -> &str {
    let p = p.trim();
    let name = p.rsplit('/').next().unwrap_or(p);
    name.strip_prefix('-').unwrap_or(name)
}

/// A program that takes typed text is in front of `s`: an agent Skiff
/// knows, a custom agent under its `sh` launch wrapper, or any other
/// program that is not a shell. A shell would run the text as a command.
fn takes_text(s: &SessionInfo) -> bool {
    let prog = s.foreground_program.as_deref().map(basename).unwrap_or("");
    if prog.is_empty() {
        return false;
    }
    if prog == "sh" {
        return s.role != Role::Shell;
    }
    !SHELLS.contains(&prog)
}

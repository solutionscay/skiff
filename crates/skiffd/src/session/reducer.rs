//! Pure session transitions. The caller supplies observations and time.
use super::attention::{live, BELL, PROMPT, REPORT, TITLE};
use super::{Front, AUTH_HOLD_MS, BUSY_HOLD_MS, GRACE_MS, IDLE_AFTER, MIN_TURN_MS, STALL_MS, STATUS_EVERY_MS};
use crate::program_status::{self, End, State as Claim, TurnStep};
use crate::screen::{has_busy_line, TitleState};
use skiff_core::session::{ProgramStatus, SessionInfo, SessionState};

#[derive(Clone)]
pub(super) struct State {
    pub info: SessionInfo,
    pub front: Front,
    pub last_work: u64,
    pub work_started: u64,
    pub fresh: bool,
    pub busy: bool,
    pub busy_now: bool,
    pub belled: bool,
    pub raised: bool,
    pub approval_since: u64,
    pub last_output: u64,
    pub status_dirty: bool,
    pub status_sent_at: u64,
}

pub(super) enum Input {
    Move {
        target: SessionState,
        cause: Option<&'static str>,
        /// A person's key moved it (see `SessionPool::write`), not the
        /// program's output.
        keys: bool,
    },
    Report {
        claim: Option<Claim>,
        view: Option<ProgramStatus>,
        /// What the reports did to the program's turn: see
        /// [`program_status::Turns::step`].
        turn: TurnStep,
    },
    ClaimLost,
    Shell,
    Exit {
        code: Option<i32>,
    },
    Seen,
    Idle {
        title: Option<TitleState>,
    },
    Bell,
    Tick,
    Scan {
        work: bool,
        busy: bool,
        approval: bool,
        asks: bool,
    },
    Title {
        old: Option<TitleState>,
        new: Option<TitleState>,
    },
}

impl Input {
    /// What this input is, in the log line that says what ended a wait.
    pub(super) fn ended_by(&self) -> &'static str {
        match self {
            // Only a key press moves a session by hand: see `SessionPool::write`.
            Input::Move { .. } => "input",
            Input::Report { .. } => "report",
            Input::ClaimLost => "program left",
            Input::Shell => "shell prompt",
            Input::Exit { .. } => "exit",
            Input::Seen => "seen",
            Input::Idle { .. } => "idle timer",
            Input::Bell => "bell",
            Input::Tick => "timer",
            Input::Scan { .. } => "screen",
            Input::Title { .. } => "title",
        }
    }
}

#[derive(Default)]
pub(super) struct Effects {
    pub state: Option<SessionState>,
    pub update: bool,
    pub turn: bool,
    pub work_started: bool,
    pub reset_fresh_busy: bool,
    pub cause_recorded: Option<&'static str>,
    pub last_work: bool,
    pub busy_seen: bool,
    pub busy_now: Option<bool>,
    pub belled: Option<bool>,
    pub raised: Option<bool>,
    pub approval_since: Option<u64>,
    pub stalled: Option<bool>,
    pub status_sent: bool,
    pub status_dirty: Option<bool>,
    pub dirty: bool,
}

fn is_auth_block(info: &SessionInfo) -> bool {
    info.program_status
        .as_ref()
        .is_some_and(|p| p.state == "blocked" && p.kind.as_deref() == Some("auth"))
}

/// Whether the session shows an `auth` block inside the first
/// [`AUTH_HOLD_MS`] after its start.
fn auth_held(info: &SessionInfo, now: u64) -> bool {
    is_auth_block(info) && now.saturating_sub(info.started_at) < AUTH_HOLD_MS
}

/// Opens the session's turn, if none is open. With [`close_turn`], the only
/// code that writes [`SessionInfo::turn`]. `start`: the turn opens because
/// the program starts work, so the program took the person's line, by
/// whatever key, and the draft is gone (#305). Not for a turn that a
/// person's key opens, or one that opens under work already running: the
/// person may still be typing.
fn open_turn(info: &mut SessionInfo, now: u64, start: bool) {
    if !info.turn.open {
        info.turn.open = true;
        info.turn.started_at = now;
        if start {
            info.draft = false;
        }
    }
}

/// Closes the session's turn. `Some`: it counts, and takes the next number.
fn close_turn(info: &mut SessionInfo, end: Option<End>, now: u64) {
    info.turn.open = false;
    if let Some(end) = end {
        info.turn.seq += 1;
        info.turn.end = Some(end.name().into());
        info.turn.ended_at = now;
    }
}

/// All time is supplied by the caller. The returned effects describe work to
/// perform after releasing the session lock.
pub(super) fn reduce(state: State, input: Input, now: u64) -> (State, Effects) {
    reduce_step(state, input, now)
}

fn move_with_effects(state: State, target: SessionState, cause: Option<&'static str>, now: u64, mut effects: Effects) -> (State, Effects) {
    let (next, result) = reduce(state, Input::Move { target, cause, keys: false }, now);
    effects.state = result.state;
    effects.update = result.update;
    effects.work_started = result.work_started;
    effects.cause_recorded = result.cause_recorded;
    (next, effects)
}

fn reduce_step(mut state: State, input: Input, now: u64) -> (State, Effects) {
    let mut effects = Effects::default();
    match input {
        Input::Move {
            target,
            cause,
            keys,
        } => {
            if state.info.state == target && cause.is_some() && state.info.waiting_cause.is_none() {
                state.info.waiting_cause = cause.map(str::to_owned);
                effects.cause_recorded = cause;
                effects.update = true;
            } else if state.info.state != target && state.info.state != SessionState::Done {
                effects.work_started =
                    target == SessionState::Working && state.info.state == SessionState::Idle;
                // With no report, work is the turn. A report opens its own.
                if target == SessionState::Working && !live(&state.info) {
                    open_turn(&mut state.info, now, !keys);
                }
                state.info.state = target;
                state.info.waiting_cause = cause
                    .filter(|_| target == SessionState::Waiting)
                    .map(str::to_owned);
                effects.cause_recorded = cause.filter(|_| target == SessionState::Waiting);
                if target == SessionState::Working
                    && state.info.program_status.as_ref().is_some_and(|p| p.ended)
                {
                    state.info.program_status = None;
                    effects.update = true;
                }
                effects.state = Some(target);
            }
        }
        Input::Report { claim, view, turn } => {
            if state.info.state == SessionState::Done {
                return (state, effects);
            }
            // The turn first: input can open one under a report that stays the same.
            let was_working = live(&state.info) && state.info.program_status.as_ref().is_some_and(|p| p.state == "working");
            match turn {
                TurnStep::None => {}
                TurnStep::Opened => open_turn(&mut state.info, now, !was_working),
                TurnStep::Closed(end) => close_turn(&mut state.info, end, now),
            }
            // A program that says it stopped has no open turn, whoever opened it.
            if matches!(claim, Some(Claim::Idle | Claim::Done | Claim::Error)) && state.info.turn.open {
                close_turn(&mut state.info, None, now);
            }
            if turn.ended() {
                state.info.unread = true;
                effects.reset_fresh_busy = true;
                effects.turn = true;
            }
            if state.info.program_status == view {
                effects.update = turn != TurnStep::None;
                return (state, effects);
            }
            let minor = matches!((&state.info.program_status, &view),
                (Some(a), Some(b)) if program_status::Records::minor_change(a, b));
            state.info.program_status = view;
            effects.stalled = Some(false);
            effects.approval_since = Some(0);
            effects.raised = Some(false);
            effects.last_work = true;
            if claim.is_some() {
                effects.belled = Some(false);
            }
            let mut target = program_status::session_state(claim, state.info.state);
            // A program that signs in by itself says so with a short auth
            // block at its start: hold it as working; the tick ends the hold.
            if target == SessionState::Waiting && auth_held(&state.info, now) {
                target = SessionState::Working;
            }
            let changed = state.info.state != target;
            effects.work_started = changed
                && target == SessionState::Working
                && state.info.state == SessionState::Idle;
            state.info.state = target;
            if changed || (target == SessionState::Waiting && state.info.waiting_cause.is_none()) {
                state.info.waiting_cause =
                    (target == SessionState::Waiting).then(|| REPORT.to_string());
                effects.cause_recorded = (target == SessionState::Waiting).then_some(REPORT);
            }
            // The reports ended and the state rules take over: work goes on as a turn.
            if claim.is_none() && target == SessionState::Working {
                open_turn(&mut state.info, now, false);
            }
            effects.state = changed.then_some(target);
            effects.update = turn != TurnStep::None || !minor || now.saturating_sub(state.status_sent_at) >= STATUS_EVERY_MS;
            effects.status_sent = effects.update;
            effects.status_dirty = Some(!effects.update);
        }
        Input::Shell => {
            if state.info.state != SessionState::Done {
                if state.info.state != SessionState::Idle {
                    state.info.state = SessionState::Idle;
                    state.info.waiting_cause = None;
                    effects.state = Some(SessionState::Idle);
                }
                effects.update = true;
                state.info.unread = true;
                effects.turn = true;
                close_turn(&mut state.info, Some(End::Done), now);
            }
        }
        Input::Exit { code } => {
            state.info.exit_code = code;
            state.info.state = SessionState::Done;
            state.info.waiting_cause = None;
            close_turn(&mut state.info, None, now);
        }
        Input::Seen => {
            let kept = state.info.program_status.as_ref().is_some_and(|p| p.ended);
            if kept {
                state.info.program_status = None;
            }
            effects.update = state.info.unread || state.info.agent_exit.is_some() || kept;
            state.info.unread = false;
            effects.dirty = state.info.agent_exit.take().is_some();
        }
        Input::ClaimLost => {
            let target = program_status::session_state(None, state.info.state);
            if target != state.info.state {
                state.info.state = target;
                state.info.waiting_cause = None;
                effects.state = Some(target);
            }
            // The program that opened the turn left. Work that goes on is
            // the next program's, and the state rules close it.
            if target == SessionState::Working {
                open_turn(&mut state.info, now, false);
            } else {
                close_turn(&mut state.info, None, now);
            }
        }
        // An observed prompt can override a claim after its grace; a live
        // claim otherwise takes precedence over inferred screen and title data.
        Input::Tick => {
            if state.info.state == SessionState::Done
                || !live(&state.info)
            {
                return (state, effects);
            }
            // The hold on a start-up auth block ran out and the block stays.
            if state.info.state == SessionState::Working
                && is_auth_block(&state.info)
                && !auth_held(&state.info, now)
            {
                let (next, transition) = reduce(
                    state,
                    Input::Move { target: SessionState::Waiting, cause: Some(REPORT), keys: false },
                    now,
                );
                effects.state = transition.state;
                effects.cause_recorded = transition.cause_recorded;
                effects.update = true;
                effects.status_sent = true;
                return (next, effects);
            }
            effects.update = state.status_dirty;
            effects.status_dirty = Some(false);
            let working = state
                .info
                .program_status
                .as_ref()
                .is_some_and(|p| p.state == "working");
            let quiet = now.saturating_sub(state.last_output) >= STALL_MS;
            if let Some(status) = state
                .info
                .program_status
                .as_mut()
                .filter(|p| working && quiet && !p.stalled)
            {
                status.stalled = true;
                effects.stalled = Some(true);
                effects.update = true;
            }
            if working
                && state.approval_since != 0
                && now.saturating_sub(state.approval_since) >= GRACE_MS
                && state.info.state == SessionState::Working
                && !state.raised
            {
                let (next, transition) = reduce(
                    state,
                    Input::Move {
                        target: SessionState::Waiting,
                        cause: Some(PROMPT),
                        keys: false,
                    },
                    now,
                );
                effects.raised = Some(true);
                effects.state = transition.state;
                effects.cause_recorded = transition.cause_recorded;
                effects.status_sent = effects.update;
                return (next, effects);
            }
            effects.status_sent = effects.update;
        }
        Input::Bell => {
            let claimed = live(&state.info);
            if !claimed && matches!(state.front, Front::Command | Front::Program) {
                let (next, mut result) = reduce(
                    state,
                    Input::Move {
                        target: SessionState::Waiting,
                        cause: Some(BELL),
                        keys: false,
                    },
                    now,
                );
                result.belled = Some(true);
                return (next, result);
            }
        }
        Input::Scan {
            work,
            busy,
            approval,
            asks,
        } => {
            if state.front == Front::Shell {
                return (state, effects);
            }
            effects.last_work = work;
            effects.busy_seen = busy;
            effects.busy_now = Some(busy);
            let claimed = live(&state.info);
            let mut target = None;
            if claimed {
                // A program can report work under its own prompt: Codex
                // says working at its question, and only its title asks.
                if approval || asks {
                    if state.approval_since == 0 {
                        effects.approval_since = Some(now);
                    }
                } else {
                    effects.approval_since = Some(0);
                    effects.raised = Some(false);
                    if state.raised
                        && state
                            .info
                            .program_status
                            .as_ref()
                            .is_some_and(|p| p.state == "working")
                    {
                        target = Some((SessionState::Working, None));
                    }
                }
            } else if approval || asks {
                effects.belled = Some(false);
                target = Some((
                    SessionState::Waiting,
                    Some(if approval { PROMPT } else { TITLE }),
                ));
            } else if state.info.state == SessionState::Waiting
                && matches!(state.front, Front::Agent(_))
                && !state.belled
            {
                effects.last_work = true;
                target = Some((SessionState::Working, None));
            } else if work && state.info.state != SessionState::Waiting {
                target = Some((SessionState::Working, None));
            }
            if let Some((target, cause)) = target {
                return move_with_effects(state, target, cause, now, effects);
            }
        }
        Input::Title { old, new } => {
            let claimed = live(&state.info);
            if old == new {
                return (state, effects);
            }
            // Under a live report, a title that asks starts the grace as a
            // prompt on the screen does; the tick raises the wait.
            if claimed {
                if new == Some(TitleState::Action) && state.approval_since == 0 {
                    effects.approval_since = Some(now);
                }
                return (state, effects);
            }
            let target = match new {
                Some(TitleState::Busy) => {
                    effects.busy_seen = true;
                    effects.last_work = true;
                    (state.info.state != SessionState::Waiting)
                        .then_some((SessionState::Working, None))
                }
                Some(TitleState::Action) => {
                    effects.belled = Some(false);
                    Some((SessionState::Waiting, Some(TITLE)))
                }
                Some(TitleState::Ready) | None => {
                    effects.last_work = old == Some(TitleState::Busy);
                    None
                }
            };
            if let Some((target, cause)) = target {
                return move_with_effects(state, target, cause, now, effects);
            }
        }
        Input::Idle { title } => {
            let quiet = now.saturating_sub(state.last_work) > IDLE_AFTER.as_millis() as u64;
            // The agent's busy line still shows and it printed lately: it
            // works through a quiet stretch. Clients read this state; none
            // reads the screen for it.
            let busy_line = state.busy_now && now.saturating_sub(state.last_output) < BUSY_HOLD_MS;
            if title != Some(TitleState::Busy)
                && !busy_line
                && quiet
                && state.info.state == SessionState::Working
                && !live(&state.info)
            {
                state.info.state = SessionState::Idle;
                let stretch = state.last_work.saturating_sub(state.work_started);
                effects.turn = match state.front {
                    Front::Agent(agent) if has_busy_line(agent) => state.busy,
                    Front::Agent(_) => !state.fresh && stretch >= MIN_TURN_MS,
                    Front::Program => !state.fresh,
                    Front::Shell | Front::Command => false,
                };
                effects.reset_fresh_busy = true;
                close_turn(&mut state.info, effects.turn.then_some(End::Quiet), now);
                effects.update = effects.turn;
                state.info.unread |= effects.turn;
                effects.state = Some(SessionState::Idle);
            }
        }
    }
    (state, effects)
}


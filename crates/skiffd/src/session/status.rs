//! OSC 7501 session status policy.
use super::attention::{end_reports, live, step};
use super::reducer::Input;
use super::{Front, Session, SessionPool};
use crate::program_status;
use crate::program_status::{Records, Report};
use crate::screen::StatusSignal;
use skiff_core::protocol::Event;
use skiff_core::session::{now_ms, SessionState};
use std::sync::atomic::Ordering;

impl SessionPool {
    /// Applies what the program reported with OSC 7501, in order. While a
    /// root record lives, it decides the state; see
    /// [`program_status::session_state`] and [`program_status::Turns::step`].
    pub(super) fn apply_status(&self, session: &Session, signals: Vec<StatusSignal>) {
        self.apply_status_at(session, signals, now_ms());
    }

    pub(super) fn apply_status_at(&self, session: &Session, signals: Vec<StatusSignal>, now: u64) {
        if signals.is_empty() {
            return;
        }
        // A shell at its prompt reports nothing. A report while it is in
        // front comes from a command that is gone, or from printed text, and
        // no return of the prompt would ever drop it. The group in front is
        // read again first: a program that just started can report before
        // the foreground watcher sees it.
        let front = session.front();
        let group = session.foreground_group().unwrap_or(0);
        if front == Front::Shell && (group == 0 || Some(group) == session.info.lock().unwrap().pid) {
            return;
        }
        // Records belong to the process group in front when they came. A
        // report under another group is another program's: the old records
        // went with their program.
        let mut records = session.records.lock().unwrap();
        if group != 0 && records.group != 0 && records.group != group {
            *records = Records::default();
        }
        // One step for each signal: one read can hold a whole turn, and a
        // turn that starts and ends inside it counts.
        let first = session.info.lock().unwrap().state;
        let mut ended = Vec::new();
        let mut send = false;
        let mut signals = signals.into_iter().peekable();
        while let Some(signal) = signals.next() {
            let old = records.root().map(|r| r.state);
            match signal {
                StatusSignal::Reset => records.clear(),
                // A new prompt: the program that said it works or waits is
                // gone, even with ssh still in front. A supported agent in
                // front is still there; a prompt it shows is not its end.
                StatusSignal::PromptStart if matches!(front, Front::Agent(_)) => {}
                StatusSignal::PromptStart => records.finish(),
                StatusSignal::Report(body) => {
                    if let Some(report) = program_status::parse(&body) {
                        if !matches!(report, Report::Probe) {
                            session.last_report_at.store(now, Ordering::Relaxed);
                        }
                        records.apply(report);
                    }
                }
            }
            let claim = records.root().map(|r| r.state);
            // A signal that leaves the root's state as it was takes its step
            // with the last one: its message or progress shows then.
            if claim == old && signals.peek().is_some() {
                continue;
            }
            if !records.is_empty() {
                records.group = group;
            }
            let mut info = session.info.lock().unwrap();
            // A result kept from a program that left stays while no new
            // records replace it.
            let view = records.view().or_else(|| {
                info.program_status
                    .clone()
                    .filter(|p| p.ended && old.is_none() && records.is_empty())
            });
            let turn = records
                .turns
                .step(old, claim, now, info.input_gen, info.output_bytes);
            let effects = step(session, &mut info, Input::Report { claim, view, turn }, now, None);
            if let Some(value) = effects.stalled { session.stalled.store(value, Ordering::Relaxed); }
            if let Some(value) = effects.approval_since { session.approval_since.store(value, Ordering::Relaxed); }
            if let Some(value) = effects.raised { session.raised.store(value, Ordering::Relaxed); }
            if effects.last_work { session.last_work.store(now, Ordering::Relaxed); }
            if let Some(value) = effects.belled { session.belled.store(value, Ordering::Relaxed); }
            if effects.reset_fresh_busy { session.fresh.store(false, Ordering::Relaxed); session.busy_seen.store(false, Ordering::Relaxed); }
            if effects.work_started { session.work_started.store(now, Ordering::Relaxed); }
            if effects.status_sent { session.status_sent_at.store(now, Ordering::Relaxed); }
            if let Some(value) = effects.status_dirty { session.status_dirty.store(value, Ordering::Relaxed); }
            if effects.turn {
                ended.push(info.turn.seq);
            }
            send |= effects.update;
        }
        if !records.is_empty() {
            records.group = group;
        }
        drop(records);
        let (state, id) = {
            let info = session.info.lock().unwrap();
            ((info.state != first).then_some(info.state), info.id.clone())
        };
        if let Some(state) = state {
            self.emit(Event::State {
                session: id.clone(),
                state,
            });
        }
        for seq in ended {
            self.emit(Event::TurnEnded { session: id.clone(), seq });
        }
        // Read again out of the lock: `info()` adds the time of the last output.
        if send {
            self.emit(Event::SessionUpdated {
                session: session.info(),
            });
        }
    }

    /// Another process group came in front of the PTY. Reports made under
    /// the one before are its program's: they stop deciding the state, and
    /// only a done or error stays to be read.
    pub(crate) fn status_group(&self, session: &Session, group: u32) {
        let (state, updated) = {
            let mut records = session.records.lock().unwrap();
            if records.is_empty() || records.group == 0 || records.group == group {
                return;
            }
            let mut info = session.info.lock().unwrap();
            if info.state == SessionState::Done {
                return;
            }
            let changed = end_reports(&mut records, &mut info);
            let effects = step(session, &mut info, Input::ClaimLost, now_ms(), None);
            let moved = effects.state.map(|state| (info.id.clone(), state));
            (moved, changed.then(|| info.clone()))
        };
        if let Some((session, state)) = state {
            self.emit(Event::State { session, state });
        }
        if let Some(session) = updated {
            self.emit(Event::SessionUpdated { session });
        }
    }

    /// Once a tick, for a program that reports: its approval prompt that
    /// outstayed the grace, a long silence while it says it works, and an
    /// update held back by [`super::STATUS_EVERY_MS`].
    pub(super) fn status_tick(&self, s: &Session) {
        self.status_tick_at(s, now_ms());
    }

    pub(super) fn status_tick_at(&self, s: &Session, now: u64) {
        let (state, updated) = {
            let mut info = s.info.lock().unwrap();
            // Resize takes screen before info. Retry on the next tick if busy.
            let cleared = info.draft && !skiff_core::watch::recent_input(&info, now)
                && s.screen.try_lock().is_ok_and(|st| s.draft.lock().unwrap().settle(&st.screen));
            if cleared {
                info.draft = false;
            }
            self.watch_input(&mut info, cleared, now);
            if info.state == SessionState::Done || !live(&info) {
                return;
            }
            let effects = step(s, &mut info, Input::Tick, now, None);
            if let Some(value) = effects.status_dirty { s.status_dirty.store(value, Ordering::Relaxed); }
            if effects.status_sent { s.status_sent_at.store(now, Ordering::Relaxed); }
            if let Some(value) = effects.stalled { s.stalled.store(value, Ordering::Relaxed); }
            if let Some(value) = effects.raised { s.raised.store(value, Ordering::Relaxed); }
            (effects.state.map(|value| (info.id.clone(), value)), effects.update)
        };
        if let Some((session, state)) = state {
            self.emit(Event::State { session, state });
        }
        if updated {
            self.emit(Event::SessionUpdated { session: s.info() });
        }
    }
}

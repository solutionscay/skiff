//! Input to a session: the writer thread, typed keys against terminal replies, paste and submit.

use super::draft::{reports_only, Draft};
use super::output::now_us;
use super::{Front, Session, SessionPool, ECHO_MS, REPLY_WINDOW_MS};
use crate::pty::Pty;
use crate::screen::{Query, MAX_QUERIES};
use anyhow::Context;
use anyhow::{anyhow, bail, Result};
use skiff_core::protocol::{Event, InputOrigin};
use skiff_core::session::{now_ms, Gate, Refusal, SessionInfo, SessionState, ENTER_DELAY};
use std::io::Write;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long after its Enter a line typed at the shell's prompt has to start
/// its program and take the front.
const LINE_STARTS: Duration = Duration::from_secs(3);

impl Session {
    // Charge each item for storage as well as payload. The reservation includes
    // the write blocked in the kernel and all parts of a delayed Enter.
    fn reserve_input(&self, cost: usize) -> Result<()> {
        const LIMIT: usize = 4 * 1024 * 1024;
        if self.queued.fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
            used.checked_add(cost).filter(|total| *total <= LIMIT)
        }).is_err() {
            tracing::warn!("session PTY input queue full");
            bail!("session PTY input queue full");
        }
        Ok(())
    }

    /// Queues input for the writer thread, in order.
    pub(super) fn send(&self, id: &str, items: Vec<Input>) -> Result<()> {
        let mut remaining = items.iter().map(Input::cost).sum();
        self.reserve_input(remaining)?;
        // Stored before the send: the reader can see the echo before this
        // thread runs again, and it must count as an echo, not as work.
        self.last_input.store(now_ms(), Ordering::Relaxed);
        self.key_pending.store(true, Ordering::Relaxed);
        for item in items {
            let cost = item.cost();
            if self.input.send(item).is_err() {
                self.queued.fetch_sub(remaining, Ordering::AcqRel);
                bail!("session {id} no longer takes input");
            }
            remaining -= cost;
        }
        Ok(())
    }

    /// Writes an answer to a query from the program: the daemon's own, or a
    /// client's (see [`Self::take_replies`]). It is not the user's input: it
    /// opens no echo window, answers no bell and counts no input.
    pub(super) fn reply(&self, data: &[u8]) -> Result<()> {
        let item = Input::Reply(data.to_vec());
        let cost = item.cost();
        self.reserve_input(cost)?;
        if self.input.send(item).is_err() {
            self.queued.fetch_sub(cost, Ordering::AcqRel);
            bail!("session no longer takes input");
        }
        Ok(())
    }

    pub(super) fn register_queries(&self, queries: &[Query]) {
        if queries.is_empty() {
            return;
        }
        let mut pending = self.queries.lock().unwrap();
        let now = Instant::now();
        pending.retain(|&(_, until)| until > now);
        let until = now + Duration::from_millis(REPLY_WINDOW_MS);
        let room = MAX_QUERIES.saturating_sub(pending.len());
        pending.extend(queries.iter().take(room).map(|&q| (q, until)));
    }

    /// Tagged answers can be stale or duplicated. Forward only the matched
    /// answers. A legacy write may contain keys, so classify it as one unit
    /// and leave both the bytes and the outstanding queries intact on a miss.
    fn take_replies(&self, data: &[u8], tagged: bool) -> Result<bool> {
        if !data.starts_with(b"\x1b") && !tagged {
            return Ok(false);
        }
        let mut pending = self.queries.lock().unwrap();
        let now = Instant::now();
        pending.retain(|&(_, until)| until > now);
        if pending.is_empty() && !tagged {
            return Ok(false);
        }
        let mut remaining = pending.clone();
        let mut accepted = Vec::new();
        let mut rest = data;
        while !rest.is_empty() {
            let Some((query, tail)) = Query::parse(rest) else {
                if tagged {
                    bail!("invalid terminal reply");
                }
                return Ok(false);
            };
            if let Some(i) = remaining.iter().position(|&(q, _)| q == query) {
                remaining.remove(i);
                accepted.extend_from_slice(&rest[..rest.len() - tail.len()]);
            } else if !tagged {
                return Ok(false);
            }
            rest = tail;
        }
        if !accepted.is_empty() {
            self.reply(&accepted)?;
            *pending = remaining;
        }
        Ok(true)
    }

    /// True shortly after input: output now is the program answering a key.
    pub(super) fn echoing(&self) -> bool {
        self.echoing_at(now_ms())
    }

    pub(super) fn echoing_at(&self, now: u64) -> bool {
        now.saturating_sub(self.last_input.load(Ordering::Relaxed)) < ECHO_MS
    }

}

impl SessionPool {
    /// Publish only edges of the quiet period and draft changes. The existing
    /// idle tick also calls this for expiry, including after a daemon reload.
    pub(super) fn watch_input(&self, info: &mut SessionInfo, draft_changed: bool, now: u64) {
        if !(info.coordinator || info.skipper.is_some()) || info.retiring || info.state == SessionState::Done {
            return;
        }
        let recent = Some(skiff_core::watch::recent_input(info, now));
        if draft_changed || info.recent_person_input != recent {
            info.recent_person_input = recent;
            self.emit(Event::SessionUpdated { session: info.clone() });
        }
    }

    /// Writes `data` to the session. Keys count as input (`input_gen`), and
    /// a person's keys (origin `terminal`) stamp `last_person_input_at` and
    /// move the draft. A reply to an open query and a focus or mouse report
    /// do none of these.
    pub fn write(&self, id: &str, data: &[u8], origin: InputOrigin) -> Result<()> {
        self.client_input(id, data, origin, false, None)
    }

    pub(crate) fn client_input(&self, id: &str, data: &[u8], origin: InputOrigin, paste: bool, reply: Option<bool>) -> Result<()> {
        let _change = self.change()?;
        let session = self.get(id).ok_or_else(|| anyhow!("no such session: {id}"))?;
        if origin == InputOrigin::Terminal && !paste && reply != Some(false)
            && session.take_replies(data, reply == Some(true))?
        {
            return Ok(());
        }
        if data.is_empty() {
            return Ok(());
        }
        let wrapped;
        let data = if paste && session.screen.lock().unwrap().screen.bracketed_paste() {
            wrapped = bracketed(data);
            &wrapped[..]
        } else {
            data
        };
        {
            // Match resize's screen -> info order. Hold the pre-key screen
            // until the draft has seen it, even if the PTY echoes at once.
            let screen = (origin == InputOrigin::Terminal).then(|| session.screen.lock().unwrap());
            // The info lock orders this write against a submit's check.
            let mut info = session.info.lock().unwrap();
            let mut draft = session.draft.lock().unwrap();
            // Reports cannot answer a bell or open an echo window. The
            // same bytes inside a paste can be part of the person's text.
            if !paste && !draft.line.in_paste() && reports_only(data) {
                return session.reply(data);
            }
            session.send(id, vec![Input::Bytes(data.to_vec())])?;
            info.input_gen += 1;
            let now = now_ms();
            if let Some(st) = screen {
                info.last_person_input_at = Some(now);
                draft.keys(data, paste, &st.screen);
            } else if !paste {
                *draft = draft.program(data);
            }
            let changed = info.draft != draft.line.draft();
            info.draft = draft.line.draft();
            self.watch_input(&mut info, changed, now);
        }
        // Input answers a bell. An agent's prompt goes when the screen says so.
        if session.belled.swap(false, Ordering::Relaxed) {
            let (state, report) = {
                let info = session.info.lock().unwrap();
                (info.state, info.program_status.as_ref().filter(|p| !p.ended).map(|p| p.state.clone()))
            };
            // A program that reports its state decides it, as a report
            // does: a wait `needs_you` set ends at its claim.
            let target = match report.as_deref() {
                None | Some("working") => Some(SessionState::Working),
                Some("blocked") => None,
                Some(_) => Some(SessionState::Idle),
            };
            if let (SessionState::Waiting, Some(target)) = (state, target) {
                self.set_state(&session, target);
            }
        }
        Ok(())
    }

    /// [`Self::submit_gated`] with no gate on the state. `Ok(false)`:
    /// refused, and nothing typed.
    pub fn submit(&self, id: &str, data: &[u8], paste: bool, enter: bool, expect: u64) -> Result<bool> {
        Ok(self.submit_gated(id, data, paste, enter, expect, Gate::None)?.is_none())
    }

    /// Types `data` and, with `enter`, presses Enter [`ENTER_DELAY`] later,
    /// only if the session took no input since the client read
    /// `input_gen == expect` and its state passes `gate`
    /// ([`SessionInfo::refuses`](skiff_core::session::SessionInfo::refuses)).
    /// The info lock holds the state, the turn and the count still from the
    /// check to the queued keys. Input that comes during the delay waits
    /// behind the Enter. `Ok(Some)`: refused, nothing typed, and why.
    pub fn submit_gated(&self, id: &str, data: &[u8], paste: bool, enter: bool, expect: u64, gate: Gate) -> Result<Option<Refusal>> {
        let _change = self.change()?;
        let session = self.get(id).ok_or_else(|| anyhow!("no such session: {id}"))?;
        let data = if paste && session.screen.lock().unwrap().screen.bracketed_paste() {
            bracketed(data)
        } else {
            data.to_vec()
        };
        let mut info = session.info.lock().unwrap();
        if let Some(why) = info.refuses(gate) {
            return Ok(Some(why));
        }
        // Ready covers the paste and one-step sends. NoPrompt also serves
        // interrupts, which must remain available while a person edits.
        let delivery = match gate {
            Gate::Ready => true,
            Gate::NoPrompt => paste || enter || data.contains(&b'\r') || data.contains(&b'\n'),
            Gate::None => false,
        };
        if info.input_gen != expect || (delivery && info.draft) {
            return Ok(Some(Refusal::Input));
        }
        let mut draft = session.draft.lock().unwrap();
        let next = if enter { Draft::restored(false) } else if paste { *draft } else { draft.program(&data) };
        let mut items = vec![Input::Bytes(data)];
        if enter {
            items.extend([Input::Pause(ENTER_DELAY), Input::Bytes(b"\r".to_vec())]);
        }
        session.send(id, items)?;
        info.input_gen += 1;
        *draft = next;
        let changed = info.draft != draft.line.draft();
        info.draft = draft.line.draft();
        // A line with Enter at the shell's prompt runs, and the program it
        // starts takes the front a moment after the Enter. Until then the
        // shell does not count as at its prompt, and the cleared group
        // makes the watcher read the front again.
        if enter && session.front() == Front::Shell {
            info.at_prompt = Some(false);
            let until = now_ms() + (ENTER_DELAY + LINE_STARTS).as_millis() as u64;
            session.line_until.store(until, Ordering::Relaxed);
            session.group.store(0, Ordering::Relaxed);
        }
        if changed { self.watch_input(&mut info, true, now_ms()); }
        Ok(None)
    }

    /// Writes `data` as a paste: inside bracketed paste when the program
    /// asked for it, else as typed text.
    pub fn paste(&self, id: &str, data: &[u8], origin: InputOrigin) -> Result<()> {
        self.client_input(id, data, origin, true, None)
    }

}

/// One item for the writer thread. A pause holds the input behind it, so a
/// submit's Enter comes after its text with nothing typed between.
pub(super) enum Input {
    Bytes(Vec<u8>),
    Pause(Duration),
    /// An answer to a query, not typed: no latency trace.
    Reply(Vec<u8>),
}

impl Input {
    fn cost(&self) -> usize {
        128 + match self {
            Self::Bytes(data) | Self::Reply(data) => data.capacity(),
            Self::Pause(_) => 0,
        }
    }
}

/// The thread that writes input to the PTY, its count of writes queued, and
/// when it first wrote since the last output. A program that stops reading its input blocks this
/// thread alone. Input after the PTY is gone is dropped and still counted
/// down, so a reload never waits on a dead session.
pub(super) fn start_writer(id: &str, pty: &Pty) -> Result<(std::sync::mpsc::Sender<Input>, Arc<AtomicUsize>, Arc<AtomicU64>)> {
    let mut writer = pty.writer().context("clone writer")?;
    let queued = Arc::new(AtomicUsize::new(0));
    let wrote = Arc::new(AtomicU64::new(0));
    let wrote_at = wrote.clone();
    let (input, input_rx) = std::sync::mpsc::channel::<Input>();
    let count = queued.clone();
    std::thread::Builder::new()
        .name(format!("pty-in-{id}"))
        .spawn(move || {
            let mut open = true;
            // Ends when the session is dropped.
            for item in input_rx {
                let cost = item.cost();
                match item {
                    Input::Bytes(data) => {
                        // Before the write: a terminal in canonical mode echoes
                        // inside it, so the reader can see the answer first.
                        // The first write since the last read: keys typed while
                        // the program is silent wait on the program, and the
                        // trace must not count that wait as skiffd's.
                        let _ = wrote_at.compare_exchange(0, now_us(), Ordering::Relaxed, Ordering::Relaxed);
                        if open && writer.write_all(&data).and_then(|_| writer.flush()).is_err() {
                            open = false;
                        }
                    }
                    Input::Pause(d) => std::thread::sleep(d),
                    Input::Reply(data) => {
                        if open
                            && writer
                                .write_all(&data)
                                .and_then(|_| writer.flush())
                                .is_err()
                        {
                            open = false;
                        }
                    }
                }
                count.fetch_sub(cost, Ordering::AcqRel);
            }
        })
        .context("spawn writer thread")?;
    Ok((input, queued, wrote))
}


/// `data` between bracketed paste marks. An end mark inside the data would
/// end the paste early and let the rest run as keys, so it is taken out.
/// Taking one out can join the bytes around it into a new one, so the passes
/// repeat until none is left (#289).
fn bracketed(data: &[u8]) -> Vec<u8> {
    const END: &[u8] = b"\x1b[201~";
    let mut body = data.to_vec();
    loop {
        let mut out = Vec::with_capacity(body.len());
        let mut i = 0;
        while i < body.len() {
            if body[i..].starts_with(END) {
                i += END.len();
            } else {
                out.push(body[i]);
                i += 1;
            }
        }
        if out.len() == body.len() {
            break;
        }
        body = out;
    }
    let mut out = b"\x1b[200~".to_vec();
    out.extend_from_slice(&body);
    out.extend_from_slice(END);
    out
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_told_from_keys() {
        fn replies(mut data: &[u8]) -> Option<usize> {
            let mut n = 0;
            while !data.is_empty() {
                data = Query::parse(data)?.1;
                n += 1;
            }
            (n > 0).then_some(n)
        }
        assert_eq!(replies(b"\x1b[?1;2c"), Some(1));
        assert_eq!(replies(b"\x1b[>0;276;0c\x1b[0n\x1b[12;40R"), Some(3));
        assert_eq!(
            replies(b"\x1b]11;rgb:1e1e/1e1e/1e1e\x1b\\\x1b]10;rgb:d4d4/d4d4/d4d4\x07"),
            Some(2)
        );
        assert_eq!(
            replies(b"\x1bP1$r0m\x1b\\\x1b[?2004;1$y\x1b[?5u\x1b[8;24;80t"),
            Some(4)
        );
        // XTVERSION's answer, as a terminal gives it.
        assert_eq!(replies(b"\x1bP>|xterm.js(5.5.0)\x1b\\"), Some(1));
        // Keys, a paste, Alt+[, and a reply with a key after it are not replies.
        for keys in [
            &b"y"[..],
            b"\r",
            b"\x1b",
            b"\x1b[A",
            b"\x1b[1;5A",
            b"\x1b[13;2u",
            b"\x1b[15~",
            b"\x1b[",
            b"\x1b[200~\x1b[?1;2c\x1b[201~",
            b"\x1b[?1;2cy",
            b"\x1b]11;rgb:0/0/0",
            b"",
        ] {
            assert_eq!(replies(keys), None, "{keys:?}");
        }
    }

    /// A client's answer to the program's query is not the user's input:
    /// it neither answers a bell nor counts as typing. Without an open
    /// query the same bytes count as keys.
    #[test]
    fn a_reply_to_a_query_is_no_input() {
        use skiff_core::session::{SessionSpec, SessionState};
        let pool = super::SessionPool::new();
        let info = pool
            .create(SessionSpec {
                command: Some("/bin/sleep".into()),
                args: vec!["30".into()],
                ..Default::default()
            })
            .unwrap();
        let session = pool.get(&info.id).unwrap();
        // A program rings, then asks for DA1 and the cursor.
        pool.on_output(&session, &info.id, b"\x07");
        assert_eq!(session.info().state, SessionState::Waiting);
        assert_eq!(session.info().waiting_cause.as_deref(), Some("bell"));
        // Handed over waiting by an older daemon: no cause until it shows one.
        session.info.lock().unwrap().waiting_cause = None;
        pool.on_output(&session, &info.id, b"\x07");
        assert_eq!(session.info().waiting_cause.as_deref(), Some("bell"), "a handed-over wait got no cause");
        pool.on_output(&session, &info.id, b"\x1b[c\x1b[6n");
        pool.write(&info.id, b"\x1b[?1;2c", skiff_core::protocol::InputOrigin::Terminal).unwrap();
        pool.write(&info.id, b"\x1b[3;1R", skiff_core::protocol::InputOrigin::Terminal).unwrap();
        let now = session.info();
        assert_eq!(
            (now.state, now.input_gen),
            (SessionState::Waiting, 0),
            "a reply counted as input"
        );
        assert!(!session.echoing(), "a reply opened the echo window");
        // A second owner or a delayed frame must not type a reply.
        let answer = |data: &[u8], reply| pool.client_input(&info.id, data, InputOrigin::Terminal, false, Some(reply));
        answer(b"\x1b[3;1R", true).unwrap();
        assert_eq!(session.info().input_gen, 0);
        assert!(answer(b"\x1b[3;1Rtext", true).is_err());
        pool.on_output(&session, &info.id, b"\x1b[6n");
        session.queries.lock().unwrap()[0].1 = Instant::now();
        answer(b"\x1b[3;1R", true).unwrap();
        assert!(!session.info().draft);
        // Both are answered: the same bytes now are keys.
        pool.write(&info.id, b"\x1b[3;1R", skiff_core::protocol::InputOrigin::Terminal).unwrap();
        let now = session.info();
        assert_eq!((now.state, now.input_gen), (SessionState::Working, 1));
        pool.on_output(&session, &info.id, b"\x1b[6n");
        answer(b"\x1b[1;5R", false).unwrap();
        assert_eq!(session.info().input_gen, 2, "Ctrl+F3 while a cursor query is open");
        answer(b"\x1b[3;1R", true).unwrap();
        assert!(session.queries.lock().unwrap().is_empty());
        assert!(session.info().draft);
        pool.kill(&info.id).unwrap();
    }

    /// A focus or mouse report does not move `input_gen`; a key does.
    #[test]
    fn a_focus_report_does_not_refuse_a_sends_enter() {
        use skiff_core::session::SessionSpec;
        let pool = super::SessionPool::new();
        let info = pool
            .create(SessionSpec { command: Some("/bin/sleep".into()), args: vec!["30".into()], ..Default::default() })
            .unwrap();
        let gen = pool.get(&info.id).unwrap().info().input_gen;
        pool.write(&info.id, b"\x1b[I\x1b[<64;10;5M\x1b[O", skiff_core::protocol::InputOrigin::Terminal).unwrap();
        assert!(pool.submit(&info.id, b"\r", false, false, gen).unwrap(), "a report is not input");
        pool.write(&info.id, b"f", skiff_core::protocol::InputOrigin::Terminal).unwrap();
        assert!(!pool.submit(&info.id, b"\r", false, false, gen + 1).unwrap(), "a key is input");
        pool.kill(&info.id).unwrap();
    }

    /// #305: only a person's keys stamp `last_person_input_at`: an app key
    /// and a paste do; `skiff send` (a submit), a resume command (a program
    /// write), a reply to a query and a focus or mouse report do not.
    #[test]
    fn only_person_input_stamps() {
        use skiff_core::protocol::InputOrigin::{Program, Terminal};
        use skiff_core::session::SessionSpec;
        let pool = super::SessionPool::new();
        let info = pool
            .create(SessionSpec { command: Some("/bin/sleep".into()), args: vec!["30".into()], ..Default::default() })
            .unwrap();
        let session = pool.get(&info.id).unwrap();
        let stamp = || session.info().last_person_input_at;
        assert_eq!(stamp(), None);
        assert!(pool.submit(&info.id, b"say hi", true, true, 0).unwrap());
        pool.write(&info.id, b"claude --resume\r", Program).unwrap();
        pool.paste(&info.id, b"launcher text", Program).unwrap();
        pool.write(&info.id, b"\x1b[I\x1b[<64;10;5M\x1b[O", Terminal).unwrap();
        pool.on_output(&session, &info.id, b"\x1b[c");
        pool.write(&info.id, b"\x1b[?1;2c", Terminal).unwrap();
        assert_eq!(stamp(), None, "only a person's keys stamp");
        assert_eq!(session.info().input_gen, 3, "a program's write still counts as input");
        let before = now_ms();
        pool.write(&info.id, b"m", Terminal).unwrap();
        let key = stamp().expect("an app key stamps");
        assert!(key >= before);
        session.info.lock().unwrap().last_person_input_at = None;
        pool.paste(&info.id, b"a pasted line", Terminal).unwrap();
        assert!(stamp().is_some(), "a person's paste stamps");
        pool.kill(&info.id).unwrap();
    }

    #[test]
    fn skipper_input_updates_only_on_transitions() {
        use skiff_core::protocol::InputOrigin::Terminal;
        use skiff_core::session::SessionSpec;
        use skiff_core::watch::QUIET_MS;

        let pool = SessionPool::new();
        let info = pool.create(SessionSpec {
            skipper: Some("project".into()),
            command: Some("/bin/sleep".into()),
            args: vec!["30".into()],
            ..Default::default()
        }).unwrap();
        let session = pool.get(&info.id).unwrap();
        let mut events = pool.subscribe();
        let mut updates = || {
            let mut states = Vec::new();
            while let Ok(event) = events.try_recv() {
                if let Event::SessionUpdated { session } = event {
                    states.push((session.recent_person_input, session.draft));
                }
            }
            states
        };
        pool.write(&info.id, b"a", Terminal).unwrap();
        pool.write(&info.id, b"b", Terminal).unwrap();
        let expiry = session.info().last_person_input_at.unwrap() + QUIET_MS;
        pool.status_tick_at(&session, expiry - 1);
        assert_eq!(updates(), [(Some(true), true)]);
        pool.status_tick_at(&session, expiry);
        pool.status_tick_at(&session, expiry + 1);
        assert_eq!(updates(), [(Some(false), true)]);
        pool.write(&info.id, b"\r", Terminal).unwrap();
        pool.status_tick_at(&session, session.info().last_person_input_at.unwrap() + QUIET_MS);
        assert_eq!(updates(), [(Some(true), false), (Some(false), false)]);
        pool.kill(&info.id).unwrap();
    }

    #[test]
    fn quiet_prompt_resolves_only_uncertain_edits() {
        use skiff_core::protocol::InputOrigin::Terminal;
        use skiff_core::session::SessionSpec;
        use skiff_core::watch::QUIET_MS;

        let pool = SessionPool::new();
        let info = pool.create(SessionSpec {
            skipper: Some("project".into()),
            command: Some("/bin/sh".into()),
            args: vec!["-c".into(), "stty raw -echo && exec sleep 30".into()],
            cols: 80,
            rows: 24,
            ..Default::default()
        }).unwrap();
        let session = pool.get(&info.id).unwrap();
        let start = Instant::now();
        while !session.pty.raw_input() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        let draw = |bytes: &[u8]| { pool.on_output(&session, &info.id, bytes); };
        let key = |bytes: &[u8]| pool.write(&info.id, bytes, Terminal).unwrap();
        let held = || {
            let before = session.info();
            let expiry = before.last_person_input_at.unwrap() + QUIET_MS;
            pool.status_tick_at(&session, expiry - 1);
            assert!(session.info().draft);
            pool.status_tick_at(&session, expiry);
            let after = session.info();
            assert_eq!(after.input_gen, before.input_gen);
            assert_eq!(after.recent_person_input, Some(false));
            after.draft
        };

        draw(b"> prior prompt\r> ");
        for bytes in [&b"\x1b[A"[..], b"\x1b[B", b"\t", b"\x15", b"\x1b[99~"] {
            key(bytes);
            assert!(!held(), "{bytes:?}");
        }
        draw(b"\x1b[?1049h");
        key(b"\x1b[A");
        draw(b"\x1b[?1049l");
        assert!(!held(), "alternate scroll");

        draw(b"\r\x1b[K> ");
        key(b"\x1b[A");
        draw(b"history\r> ");
        assert!(held(), "history with cursor at start");
        key(b"\x1b[B");
        draw(b"\r\x1b[K> ");
        assert!(!held());

        key(b" ");
        draw(b" ");
        key(b"\x01");
        draw(b"\r> ");
        assert!(held(), "cursor motion over a typed space");
        key(b"\x03");
        key(b"draft");
        assert!(held(), "no echo");
        draw(b"draft");
        key(b"\x1b");
        assert!(held(), "Esc left the text");
        key(b"\x15");
        draw(b"\r\x1b[K> ");
        assert!(!held());
        key(b"\t");
        key(b"\x1b[200~hidden\x1b[201~");
        assert!(held(), "paste after an uncertain key");
        pool.kill(&info.id).unwrap();
    }

    #[test]
    fn terminal_controls_and_paste_boundaries() {
        use skiff_core::protocol::InputOrigin::Terminal;
        use skiff_core::session::{SessionSpec, SessionState};
        let pool = SessionPool::new();
        let info = pool.create(SessionSpec {
            command: Some("/bin/sleep".into()),
            args: vec!["30".into()],
            ..Default::default()
        }).unwrap();
        let session = pool.get(&info.id).unwrap();
        let key = |data: &[u8]| pool.write(&info.id, data, Terminal).unwrap();
        let draft = || session.info().draft;
        let reports = b"\x1b[I\x1b[<0;2;3M\x1b[<0;2;3m\x1b[<65;2;3M\x1b[M !!\x1b[O";
        pool.on_output(&session, &info.id, b"\x07");
        key(reports);
        assert_eq!(session.info().state, SessionState::Waiting);
        assert_eq!(session.info().input_gen, 0);
        assert!(!draft());
        key(b"x");
        key(reports);
        assert!(draft());
        key(b"\x7f");
        assert!(!draft());

        for (name, data) in [
            ("home", &b"\x01"[..]), ("end", b"\x05"), ("redraw", b"\x0c"),
            ("insert", b"\x1b[2~"), ("empty paste", b"\x1b[200~\x1b[201~"),
            ("release", b"\x1b[97;1:3u"), ("modifier", b"\x1b[57441;2:1u"),
        ] {
            key(data);
            assert!(!draft(), "{name} created a draft");
            key(b"\x03");
            key(b"x");
            key(data);
            assert!(draft(), "{name} cleared a draft");
            key(b"\x03");
        }
        key(b"x\x1b[13;1:3u");
        assert!(draft(), "Enter release");
        key(b"\x03");
        pool.paste(&info.id, b"x\n", Terminal).unwrap();
        assert!(draft(), "marked paste");
        key(b"\x03");
        key(b"\x1b[200~x");
        key(b"\r");
        assert!(draft(), "split paste");
        key(b"\x1b[20");
        key(b"1~");
        assert!(draft());
        key(b"\r");
        assert!(!draft());
        key(b"\x1b[200~");
        key(b"\x1b[201~");
        assert!(!draft(), "empty paste across writes");
        key(b"\x1b[20");
        key(b"0~x\r");
        assert!(draft(), "split opening marker");
        key(b"\x1b[201~\r");
        assert!(!draft());
        key(b"\x1b[200~");
        key(reports);
        key(b"\x1b[201~");
        assert!(draft(), "report bytes inside a paste");
        pool.paste(&info.id, b"\r", InputOrigin::Program).unwrap();
        assert!(draft(), "a program paste cannot submit a draft");
        let gen = session.info().input_gen;
        assert_eq!(pool.submit_gated(&info.id, b"\r", false, false, gen, Gate::NoPrompt).unwrap(), Some(Refusal::Input));
        assert_eq!(session.info().input_gen, gen);
        key(b"\x03");
        key(b"\x1b[57352u\x7f");
        assert!(draft(), "history recall has no known length");
        pool.kill(&info.id).unwrap();
    }

    /// #305: the session's `draft` follows the person's keys through the
    /// pool, for a plain program: text sets it, Backspaces to empty and an
    /// Enter clear it; a program's paste and a reply never set it; a
    /// program's Enter sends the line.
    #[test]
    fn draft_follows_person_keys() {
        use skiff_core::protocol::InputOrigin::{Program, Terminal};
        use skiff_core::session::SessionSpec;
        let pool = super::SessionPool::new();
        let info = pool
            .create(SessionSpec { command: Some("/bin/sleep".into()), args: vec!["30".into()], ..Default::default() })
            .unwrap();
        let session = pool.get(&info.id).unwrap();
        let draft = || session.info().draft;
        assert!(!draft());
        pool.paste(&info.id, b"[watch] text", Program).unwrap();
        pool.on_output(&session, &info.id, b"\x1b[c");
        pool.write(&info.id, b"\x1b[?1;2c", Terminal).unwrap();
        pool.write(&info.id, b"\x1b[I", Terminal).unwrap();
        assert!(!draft(), "no person's text");
        pool.write(&info.id, b"h", Terminal).unwrap();
        pool.write(&info.id, b"i", Terminal).unwrap();
        assert!(draft(), "a person's text");
        pool.write(&info.id, b"\x7f", Terminal).unwrap();
        assert!(draft());
        pool.write(&info.id, b"\x7f", Terminal).unwrap();
        assert!(!draft(), "erased to empty");
        pool.write(&info.id, b"\x1b[D", Terminal).unwrap();
        assert!(!draft(), "Left on an empty line");
        pool.write(&info.id, b"\x1b[A", Terminal).unwrap();
        assert!(draft(), "Up may recall history");
        pool.write(&info.id, b"\r", Terminal).unwrap();
        assert!(!draft(), "sent");
        pool.write(&info.id, b"half", Terminal).unwrap();
        let gen = session.info().input_gen;
        assert!(pool.submit(&info.id, b"more", true, false, gen).unwrap());
        assert!(draft(), "a program's paste leaves the person's draft");
        assert!(pool.submit(&info.id, b"", false, true, gen + 1).unwrap());
        assert!(!draft(), "a program's Enter sends the line");
        pool.kill(&info.id).unwrap();
    }

    /// A report cannot tell whether the program consumed a line.
    #[test]
    fn draft_survives_turn_changes() {
        use crate::session::{Front, ECHO_MS};
        use skiff_core::protocol::InputOrigin::Terminal;
        use skiff_core::session::SessionSpec;
        let pool = super::SessionPool::new();
        let spec = || SessionSpec { command: Some("/bin/sleep".into()), args: vec!["30".into()], ..Default::default() };
        let info = pool.create(spec()).unwrap();
        let session = pool.get(&info.id).unwrap();
        pool.set_front(&session, Front::Agent("codex"));
        let report = |state: &str| pool.on_output(&session, &info.id, format!("\x1b]7501;state={state}:app=codex\x07").as_bytes());
        let draft = || session.info().draft;
        report("idle");
        let gen = session.info().input_gen;
        pool.write(&info.id, b"draft", Terminal).unwrap();
        for expect in [gen, gen + 1] {
            assert_eq!(pool.submit_gated(&info.id, b"notice", true, false, expect, Gate::Ready).unwrap(), Some(Refusal::Input));
        }
        pool.write(&info.id, b"\x7f\x7f\x7f\x7f\x7f", Terminal).unwrap();
        assert!(!draft());
        // Shift+Enter may just insert a newline.
        pool.write(&info.id, b"fix it\x1b[13;2u", Terminal).unwrap();
        assert!(draft());
        report("working");
        assert!(session.info().turn.open);
        assert!(draft(), "work cannot confirm submission");
        pool.write(&info.id, b"x\x7f", Terminal).unwrap();
        assert!(draft(), "the uncertain line survives");
        let gen = session.info().input_gen;
        assert_eq!(pool.submit_gated(&info.id, b"\r", false, false, gen, Gate::NoPrompt).unwrap(), Some(Refusal::Input));
        assert_eq!(session.info().input_gen, gen);
        pool.write(&info.id, b"\r", Terminal).unwrap();
        assert!(!draft());
        // Work left running after done: the person's text, then a report.
        report("done");
        report("working");
        assert!(!session.info().turn.open, "background work");
        pool.write(&info.id, b"next", Terminal).unwrap();
        report("working");
        assert!(session.info().turn.open, "input during the work opens a turn");
        assert!(draft(), "a turn under running work keeps the draft");
        pool.kill(&info.id).unwrap();

        // A program with no reports rings; the person's key answers it and
        // opens the turn. A Backspace then leaves the draft that was there.
        let info = pool.create(spec()).unwrap();
        let session = pool.get(&info.id).unwrap();
        pool.set_front(&session, Front::Program);
        session.last_work.store(0, std::sync::atomic::Ordering::Relaxed);
        pool.idle_if_quiet(&session);
        pool.write(&info.id, b"abc", Terminal).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(ECHO_MS + 50));
        pool.on_output(&session, &info.id, b"\x07");
        assert_eq!(session.info().state, skiff_core::session::SessionState::Waiting);
        assert!(!session.info().turn.open);
        pool.write(&info.id, b"d", Terminal).unwrap();
        assert!(session.info().turn.open, "the key opened a turn");
        pool.write(&info.id, b"\x7f", Terminal).unwrap();
        assert!(session.info().draft, "a turn the person's key opened keeps the draft");
        pool.kill(&info.id).unwrap();
    }

    #[test]
    fn a_nested_end_mark_does_not_end_a_paste() {
        let out = bracketed(b"echo a\x1b[20\x1b[201~1~id\r");
        assert_eq!(out, b"\x1b[200~echo aid\r\x1b[201~");
        let end = b"\x1b[201~";
        assert_eq!(out.windows(end.len()).filter(|w| w == end).count(), 1);
    }

    /// `unblock` ends a wait that a send set, and types nothing. An
    /// approval prompt, a question, a bell, a title or a blocked report
    /// stays for the person.
    #[test]
    fn unblock_ends_only_a_wait_that_a_send_set_and_types_nothing() {
        use skiff_core::session::{ProgramStatus, SessionSpec, SessionState};
        let pool = super::SessionPool::new();
        let info = pool
            .create(SessionSpec { command: Some("/bin/sleep".into()), args: vec!["30".into()], ..Default::default() })
            .unwrap();
        let id = info.id.clone();
        let session = pool.get(&id).unwrap();
        let wait = |cause: &str| {
            let mut i = session.info.lock().unwrap();
            i.state = SessionState::Waiting;
            i.waiting_cause = Some(cause.into());
            session.belled.store(true, std::sync::atomic::Ordering::Relaxed);
        };
        let now = || {
            let i = session.info();
            (i.state, i.waiting_cause, i.input_gen)
        };
        pool.needs_you(&id, "send not confirmed: paste (nothing showed)".into()).unwrap();
        pool.unblock(&id).unwrap();
        assert_eq!(now(), (SessionState::Idle, None, 0));
        assert!(!session.belled.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!session.echoing(), "unblock typed into the pane");
        for cause in ["prompt", "bell", "title", "report", "approval or question"] {
            wait(cause);
            let e = pool.unblock(&id).unwrap_err().to_string();
            assert!(e.contains("waits for the person"), "{cause}: {e}");
            assert_eq!(now(), (SessionState::Waiting, Some(cause.into()), 0), "{cause}");
        }
        // A program that reports its state decides where the wait goes.
        let report = |state: &str| ProgramStatus { state: state.into(), kind: Some("question".into()), msg: None, title: None, progress: None, app: None, stalled: false, ended: false, children: Default::default() };
        session.info.lock().unwrap().program_status = Some(report("working"));
        wait("send not confirmed: enter");
        pool.unblock(&id).unwrap();
        assert_eq!(now(), (SessionState::Working, None, 0));
        session.info.lock().unwrap().program_status = Some(report("blocked"));
        wait("send not confirmed: enter");
        pool.unblock(&id).unwrap();
        assert_eq!(now(), (SessionState::Waiting, Some("report".into()), 0));
        // A prompt or an asking title came after the send's wait: kept.
        session.info.lock().unwrap().program_status = None;
        *session.title_state.lock().unwrap() = Some(crate::screen::TitleState::Action);
        wait("send not confirmed: paste (nothing showed)");
        assert!(pool.unblock(&id).unwrap_err().to_string().contains("waits for the person"));
        assert_eq!(now(), (SessionState::Waiting, Some("send not confirmed: paste (nothing showed)".into()), 0));
        *session.title_state.lock().unwrap() = None;
        // Not waiting: nothing to end.
        session.info.lock().unwrap().state = SessionState::Idle;
        assert!(pool.unblock(&id).unwrap_err().to_string().contains("not waiting"));
        pool.kill(&id).unwrap();
    }
}

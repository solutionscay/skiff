//! The message queue (#374). `skiff send` to a session with an open turn
//! adds its text to the session's line. The one rule: the first message
//! goes when a turn of that program ends with `done`, as [`Turn`] records
//! it. skiffd then runs `skiff send` from beside its own binary, as it does
//! for schedules, so a delivery is the send that exists.
//!
//! One process owns the lines, under one lock. They are saved in
//! `queue.json` beside the workspace file at each change.
//!
//! [`Turn`]: skiff_core::session::Turn

use std::{collections::BTreeMap, io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf, process::Stdio, sync::Arc, time::Duration};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use skiff_core::{
    protocol::{Event, Response},
    session::{now_ms, QueueInfo, QueueOp, Queued, SessionInfo, SessionState},
};
use tokio::{io::AsyncWriteExt, process::Child, sync::broadcast::error::RecvError};

use super::SessionPool;

/// How often skiffd looks at each line again: a draft or recent typing ends
/// with no event.
const EVERY: Duration = Duration::from_secs(5);
/// A person who typed this short a time ago may type on.
const TYPING_MS: u64 = 5000;
/// A delivery that takes longer is stopped, and its message is not confirmed.
const LIMIT: Duration = Duration::from_secs(60);

const QUEUED: &str = "queued";
const SENDING: &str = "sending";
const NOT_CONFIRMED: &str = "not confirmed";

/// Every session's line, as the file holds them.
#[derive(Serialize, Deserialize, Default, Clone)]
pub(super) struct Lines {
    /// The last message id given.
    #[serde(default)]
    next: u64,
    #[serde(default)]
    lines: BTreeMap<String, Line>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct Line {
    /// The line goes on only after a turn with a number above this one: the
    /// turn that was open when the first message came, the turn a delivery
    /// started, or the next one after a delivery failed.
    #[serde(default)]
    after: u64,
    /// Why the line stopped, until that turn ends.
    #[serde(default)]
    why: Option<String>,
    messages: Vec<Queued>,
}

impl Line {
    /// `Ok`: the first message goes now. `Err`: it waits, and why. `None`
    /// is no fault: a turn is open, or a delivery runs.
    fn hold(&self, s: &SessionInfo, now: u64) -> Result<(), Option<String>> {
        let wait = |why: &str| Err(Some(why.to_string()));
        let Some(first) = self.messages.first() else { return Err(None) };
        if first.state == SENDING {
            return Err(None);
        }
        if s.state == SessionState::Done {
            return wait("the program exited");
        }
        let live = s.program_status.as_ref().filter(|p| !p.ended);
        if first.agent != s.foreground_program || first.app.as_ref() != live.and_then(|p| p.app.as_ref()) {
            return wait("another program is in front");
        }
        if first.state == NOT_CONFIRMED {
            return wait("the first message is not confirmed");
        }
        if s.state == SessionState::Waiting {
            return wait("the session waits for a person");
        }
        // A program can report work again after `done`, with no new turn.
        let works = s.turn.open || live.is_some_and(|p| p.state == "working");
        if s.turn.seq <= self.after {
            return Err(self.why.clone().or_else(|| (!works).then(|| "waiting for the next completed turn".into())));
        }
        if works {
            return Err(None);
        }
        match s.turn.end.as_deref() {
            Some("done") => {}
            end => return Err(Some(format!("the last turn ended: {}", end.unwrap_or("unknown")))),
        }
        if s.draft {
            return wait("the person has a draft");
        }
        if s.last_person_input_at.is_some_and(|t| now.saturating_sub(t) < TYPING_MS) {
            return wait("the person typed in the last 5 seconds");
        }
        Ok(())
    }

    /// Records how the delivery of message `id` ended. `before`: `after`
    /// as it was when the delivery started. `seq`: the session's turn count now.
    fn settle(&mut self, id: u64, code: i32, said: &str, before: u64, seq: u64) {
        let Some(at) = self.messages.iter().position(|m| m.id == id) else { return };
        match code {
            0 => drop(self.messages.remove(at)),
            // Nothing was typed: it goes at the next chance.
            3 | 4 | 9 => (self.messages[at].state, self.after) = (QUEUED.into(), before),
            // Typed, and not confirmed: never sent again on its own.
            8 | 11 => (self.messages[at].state, self.after) = (NOT_CONFIRMED.into(), seq),
            _ => (self.messages[at].state, self.after, self.why) = (QUEUED.into(), seq, Some(said.to_string())),
        }
    }
}

impl Lines {
    fn file() -> PathBuf {
        crate::paths::state().with_file_name("queue.json")
    }

    /// Writes the file, with mode 0600: it holds the messages' text.
    fn save(&self) -> Result<()> {
        let file = Self::file();
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        let done = (|| -> Result<()> {
            let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
            f.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
            std::fs::rename(&tmp, &file).with_context(|| format!("write {}", file.display()))
        })();
        done.map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            tracing::warn!("queue: cannot save {}: {e:#}", file.display());
            anyhow!("cannot save the queue: {e:#}")
        })
    }

    /// Drops the lines of closed sessions. `lost`: the workspace did not
    /// load, so a missing session says nothing, and every line stays.
    fn prune(&mut self, lost: bool, live: impl Fn(&str) -> bool) -> bool {
        let before = self.lines.len();
        if !lost {
            self.lines.retain(|id, _| live(id));
        }
        self.lines.len() != before
    }

    /// The file's lines, at a start. A message that was `sending` may be
    /// typed: it is not confirmed. `restored`: the sessions are new shells,
    /// so each line waits for a turn of the program a person starts again.
    fn load(text: &str, restored: bool) -> Result<Self> {
        let mut q: Self = serde_json::from_str(text)?;
        for line in q.lines.values_mut() {
            for m in line.messages.iter_mut().filter(|m| m.state == SENDING) {
                m.state = NOT_CONFIRMED.into();
            }
            if restored {
                (line.after, line.why) = (0, Some("skiffd restarted".into()));
            }
        }
        Ok(q)
    }
}

/// A delivery that runs: its message, the line's `after` before it, and the CLI.
struct Delivery {
    message: Queued,
    before: u64,
    child: Child,
}

impl SessionPool {
    /// Loads the lines and starts the task that moves them.
    pub fn spawn_queue(self: &Arc<Self>, restored: bool) {
        match std::fs::read_to_string(Lines::file()) {
            Ok(text) => match Lines::load(&text, restored) {
                Ok(q) => *self.queue.lock().unwrap() = q,
                Err(e) => tracing::error!("queue: cannot read {}: {e:#}", Lines::file().display()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::error!("queue: cannot read {}: {e:#}", Lines::file().display()),
        }
        let pool = self.clone();
        tokio::spawn(async move {
            let mut events = pool.subscribe();
            let mut tick = tokio::time::interval(EVERY);
            loop {
                let one = tokio::select! {
                    e = events.recv() => match e {
                        Ok(Event::TurnEnded { session, .. }) => Some(session),
                        Ok(_) => continue,
                        Err(RecvError::Lagged(_)) => None,
                        Err(RecvError::Closed) => return,
                    },
                    _ = tick.tick() => None,
                };
                pool.queue_look(one);
            }
        });
    }

    /// Looks at one line, or at each. A closed session takes its line with it.
    fn queue_look(self: &Arc<Self>, one: Option<String>) {
        let ids: Vec<String> = {
            let mut q = self.queue.lock().unwrap();
            if q.prune(self.load_error.lock().unwrap().is_some(), |id| self.get(id).is_some()) {
                let _ = q.save();
            }
            q.lines.keys().filter(|id| one.as_ref().is_none_or(|o| o == *id)).cloned().collect()
        };
        for id in ids {
            self.queue_go(&id);
        }
    }

    /// Sends the first message of `id`'s line if the rule lets it go.
    fn queue_go(self: &Arc<Self>, id: &str) {
        match self.queue_start(id, false) {
            Ok(Some(delivery)) => {
                let (pool, id) = (self.clone(), id.to_string());
                tokio::spawn(async move { pool.queue_finish(&id, delivery).await });
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!("queue: session {id}: {e:#}");
                if let Some(line) = self.queue.lock().unwrap().lines.get_mut(id) {
                    line.why = Some(format!("{e:#}"));
                }
            }
        }
        self.queue_publish(id);
    }

    /// Marks the first message `sending`, saves that, and starts the CLI
    /// that types it. `None`: the line waits. `force`: `skiff queue next`,
    /// which leaves every check to the send itself.
    fn queue_start(&self, id: &str, force: bool) -> Result<Option<Delivery>> {
        // A reload must not have this process running, nor miss the mark.
        let _change = self.change()?;
        let session = self.get(id).ok_or_else(|| anyhow!("no such session: {id}"))?;
        let info = session.info();
        let mut q = self.queue.lock().unwrap();
        let Some(line) = q.lines.get_mut(id) else { return Ok(None) };
        if force && line.messages.first().is_some_and(|m| m.state == SENDING) {
            bail!("a delivery runs");
        }
        if !force && line.hold(&info, now_ms()).is_err() {
            return Ok(None);
        }
        let Some(first) = line.messages.first() else { return Ok(None) };
        let cli = crate::schedule::cli().ok_or_else(|| anyhow!("no skiff CLI beside skiffd"))?;
        let child = tokio::process::Command::new(&cli)
            .arg("--socket")
            .arg(crate::paths::socket())
            .args(["send", id, "-", "--enter", "--no-queue", "--queued"])
            .args([first.agent.as_deref().unwrap_or(""), first.app.as_deref().unwrap_or("")])
            .env_remove("SKIFF_SESSION")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("start {}", cli.display()))?;
        let undo = q.clone();
        let line = q.lines.get_mut(id).expect("read above");
        let before = std::mem::replace(&mut line.after, info.turn.seq);
        line.why = None;
        line.messages[0].state = SENDING.into();
        let message = line.messages[0].clone();
        // The child gets its text only after the mark is on disk.
        if let Err(e) = q.save() {
            *q = undo;
            return Err(e);
        }
        Ok(Some(Delivery { message, before, child }))
    }

    /// Gives the CLI its text, waits for it, and records the outcome.
    /// Returns the exit code and the last line it said.
    async fn queue_finish(self: &Arc<Self>, id: &str, mut d: Delivery) -> (i32, String) {
        let run = async {
            if let Some(mut stdin) = d.child.stdin.take() {
                let _ = stdin.write_all(d.message.text.as_bytes()).await;
            }
            d.child.wait_with_output().await
        };
        let (code, said) = match tokio::time::timeout(LIMIT, run).await {
            Ok(Ok(out)) => {
                let err = String::from_utf8_lossy(&out.stderr);
                let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
                let code = out.status.code().unwrap_or(1);
                (code, last.trim_start_matches("skiff: ").to_string())
            }
            Ok(Err(e)) => (1, format!("the delivery failed: {e}")),
            // The text can be typed.
            Err(_) => (8, format!("the delivery did not end in {} seconds", LIMIT.as_secs())),
        };
        let said = if said.is_empty() && code != 0 { format!("the delivery ended with exit {code}") } else { said };
        let seq = self.get(id).map_or(0, |s| s.info().turn.seq);
        {
            let mut q = self.queue.lock().unwrap();
            if let Some(line) = q.lines.get_mut(id) {
                line.settle(d.message.id, code, &said, d.before, seq);
                if line.messages.is_empty() {
                    q.lines.remove(id);
                }
            }
            let _ = q.save();
        }
        tracing::info!("queue: session {id}: message {} ended with exit {code}", d.message.id);
        // Its turn can have ended already. After a refusal, the next look decides.
        if code == 0 {
            self.queue_go(id);
        } else {
            self.queue_publish(id);
        }
        (code, said)
    }

    /// Writes the line's count and wait into the session's info, and sends
    /// `SessionUpdated` when they changed.
    fn queue_publish(&self, id: &str) {
        let Some(session) = self.get(id) else { return };
        {
            let q = self.queue.lock().unwrap();
            let mut info = session.info.lock().unwrap();
            // A line that can go and still waits did not start: `why` has the error.
            let queue = q.lines.get(id).map(|l| QueueInfo { count: l.messages.len() as u32, wait: l.hold(&info, now_ms()).map_or_else(|w| w, |()| l.why.clone()) });
            if info.queue == queue {
                return;
            }
            info.queue = queue;
        }
        self.emit(Event::SessionUpdated { session: session.info() });
    }

    /// Answers [`Request::Queue`](skiff_core::protocol::Request::Queue).
    pub async fn queue_request(self: &Arc<Self>, id: &str, op: QueueOp) -> Result<Response> {
        let session = self.get(id).ok_or_else(|| anyhow!("no such session: {id}"))?;
        let mut sent = None;
        if op == QueueOp::Next {
            let delivery = self.queue_start(id, true)?.ok_or_else(|| anyhow!("no message waits"))?;
            sent = Some(self.queue_finish(id, delivery).await);
        } else {
            let info = session.info();
            let list = op == QueueOp::List;
            let mut q = self.queue.lock().unwrap();
            let undo = q.clone();
            match op {
                QueueOp::Add { text, by } => {
                    let Some(live) = info.program_status.as_ref().filter(|p| !p.ended) else {
                        bail!("the program in front does not report its state");
                    };
                    q.next += 1;
                    let m = Queued { id: q.next, text, added_at: now_ms(), by, agent: info.foreground_program.clone(), app: live.app.clone(), state: QUEUED.into() };
                    let line = q.lines.entry(id.to_string()).or_default();
                    if line.messages.is_empty() {
                        // The turn that is open now ends it. If that turn just ended, it counts.
                        line.after = if info.turn.open { info.turn.seq } else { info.turn.seq.saturating_sub(1) };
                    }
                    line.messages.push(m);
                }
                QueueOp::Rm { id: n } => {
                    let line = q.lines.get_mut(id).ok_or_else(|| anyhow!("no message {n}"))?;
                    let at = line.messages.iter().position(|m| m.id == n).ok_or_else(|| anyhow!("no message {n}"))?;
                    if line.messages[at].state == SENDING {
                        bail!("message {n} is being sent");
                    }
                    line.messages.remove(at);
                }
                QueueOp::Clear => {
                    if let Some(line) = q.lines.get_mut(id) {
                        line.messages.retain(|m| m.state == SENDING);
                    }
                }
                QueueOp::List | QueueOp::Next => {}
            }
            if q.lines.get(id).is_some_and(|l| l.messages.is_empty()) {
                q.lines.remove(id);
            }
            // Not saved is not accepted: the sender gets the error.
            if !list {
                if let Err(e) = q.save() {
                    *q = undo;
                    return Err(e);
                }
            }
        }
        self.queue_go(id);
        let info = session.info();
        let q = self.queue.lock().unwrap();
        let messages = q.lines.get(id).map(|l| l.messages.clone()).unwrap_or_default();
        Ok(Response::Queue { messages, wait: info.queue.and_then(|q| q.wait), sent })
    }
}

#[cfg(test)]
mod tests;

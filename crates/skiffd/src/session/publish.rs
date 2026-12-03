//! The one place a change leaves the pool (#317).
//!
//! [`SessionPool::emit`] sends the live signal every client hears.
//! [`log`] hands a durable event to the event log. Both only queue: no
//! lock, no wait, so they are safe under a session's lock and on a PTY
//! reader. The sender is private to this file, so no other code can send
//! around it.

use serde_json::{json, Value};
use skiff_core::{
    events::{TURN_ENDED, WAIT_BEGAN, WAIT_ENDED},
    protocol::Event,
    session::{now_ms, SessionInfo},
};
use tokio::sync::broadcast;

use super::SessionPool;
use crate::events::{record, Record};

pub struct Publisher {
    tx: broadcast::Sender<Event>,
}

impl Publisher {
    pub(super) fn new() -> Self {
        let (tx, _) = broadcast::channel(4096);
        Self { tx }
    }
}

impl SessionPool {
    /// Sends a live signal to every client. One with no listener is dropped.
    pub(crate) fn emit(&self, event: Event) {
        let _ = self.publish.tx.send(event);
    }

    /// Every live signal from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.publish.tx.subscribe()
    }
}

/// Hands one event about `info`'s session to the event log.
pub(super) fn log(kind: &'static str, info: &SessionInfo, data: Value) {
    record(Record { at: now_ms(), kind, session: Some(info.id.clone()), gen: info.generation(), data });
}

/// What a wait is: its cause, and what a blocked program waits for.
pub(super) fn wait_of(info: &SessionInfo) -> Value {
    let kind = info.program_status.as_ref().filter(|p| !p.ended && p.state == "blocked").and_then(|p| p.kind.clone());
    json!({ "cause": info.waiting_cause, "kind": kind })
}

pub(super) fn wait_began(info: &SessionInfo) {
    log(WAIT_BEGAN, info, wait_of(info));
}

/// `wait`: [`wait_of`] the wait, read before it ended.
pub(super) fn wait_ended(info: &SessionInfo, wait: Value) {
    log(WAIT_ENDED, info, wait);
}

/// The turn `info.turn.seq` ended and counts.
pub(super) fn turn_ended(info: &SessionInfo) {
    log(TURN_ENDED, info, json!({ "seq": info.turn.seq, "end": info.turn.end }));
}

/// What a session is, for its `session.*` events.
pub(super) fn session_data(info: &SessionInfo) -> Value {
    json!({ "role": info.role, "agent": info.was.as_ref().map(|w| w.agent.clone()), "cwd": info.cwd })
}

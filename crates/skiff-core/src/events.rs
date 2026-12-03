//! The event log's records and the messages of its four requests (#317).
//!
//! skiffd writes each event to `events.db` and gives it a number at commit.
//! A consumer follows the log from a cursor, so one that starts again loses
//! nothing. Delivery is at least once: a consumer drops a repeat by
//! [`LogEvent::id`]. A consumer skips a kind or a field it does not know.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The feature a daemon with an event log names in its `Pong`.
pub const FEATURE: &str = "events@1";
/// The version of [`LogEvent`].
pub const V: u32 = 1;
/// The most events in one pushed page.
pub const PAGE: usize = 256;
/// The most events one `events_read` gives.
pub const READ_MAX: usize = 500;

pub const DAEMON_STARTED: &str = "daemon.started";
pub const DAEMON_RELOADED: &str = "daemon.reloaded";
pub const LOG_GAP: &str = "log.gap";
pub const SESSION_CREATED: &str = "session.created";
pub const SESSION_RESTORED: &str = "session.restored";
pub const SESSION_EXITED: &str = "session.exited";
pub const SESSION_REMOVED: &str = "session.removed";
pub const TURN_ENDED: &str = "turn.ended";
pub const WAIT_BEGAN: &str = "wait.began";
pub const WAIT_ENDED: &str = "wait.ended";
pub const TASK_CHANGED: &str = "task.changed";

/// Why a `log.gap` was written: events may be missing before it.
pub const GAP_UNCLEAN: &str = "unclean_stop";
pub const GAP_OVERFLOW: &str = "overflow";
pub const GAP_DISK: &str = "disk";
pub const GAP_LEDGER: &str = "ledger_rewound";

/// The log's state, in `events_opened` and `events_status`.
pub const OK: &str = "ok";
pub const RESET: &str = "reset";
pub const DEGRADED: &str = "degraded";
/// The log writes, and the disk that holds it has little free space.
pub const LOW: &str = "low";
pub const OFF: &str = "off";

/// One event of the log.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LogEvent {
    pub v: u32,
    /// Unique for ever: the consumer's key for a repeat.
    pub id: String,
    /// The log that holds it. A new file is a new log.
    pub log: String,
    /// Its number, from 1, given at commit.
    pub seq: u64,
    /// Unix time in milliseconds.
    pub at: u64,
    pub kind: String,
    #[serde(default)]
    pub session: Option<String>,
    /// The session's generation: its start time.
    #[serde(default)]
    pub gen: Option<u64>,
    /// A ledger task's uid.
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub data: Value,
}

/// Where a consumer with no stored cursor starts: a cursor it kept itself.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum After {
    /// A number in the log the daemon holds now.
    Seq(u64),
    /// A number with the log and the event it named, so another log, or
    /// another event under that number, is found out.
    Kept {
        log: String,
        seq: u64,
        #[serde(default)]
        id: Option<String>,
    },
}

/// A page of the log, pushed to the connection that holds `sub`, and the
/// end of a subscription.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum LogMessage {
    Log {
        /// The subscription's name. `None`: one with no name.
        #[serde(default)]
        sub: Option<String>,
        events: Vec<LogEvent>,
    },
    /// Another connection opened the name, or the log closed.
    LogClosed {
        #[serde(default)]
        sub: Option<String>,
    },
}

/// The state of the ledger's ingest: [`OK`], [`FAILED`] or [`NO_JOURNAL`].
pub const FAILED: &str = "failed";
pub const NO_JOURNAL: &str = "no_journal";

/// How far the log has read the ledger's journal.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct IngestStatus {
    pub state: String,
    /// The last journal row that is an event.
    pub high: u64,
    /// The journal's highest row.
    pub journal: u64,
    /// Why the last read failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One named subscription, in `events_status`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SubStatus {
    pub name: String,
    pub cursor: u64,
    /// Head minus cursor.
    pub lag: u64,
    /// A connection holds it now.
    pub held: bool,
}

/// The newest failure of the log.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Failure {
    /// Unix time in milliseconds.
    pub at: u64,
    pub what: String,
    /// When the log wrote again. `None`: it has not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_at: Option<u64>,
    /// Events not recorded meanwhile.
    #[serde(default)]
    pub lost: u64,
}

/// The reply to `events_status`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct LogStatus {
    /// [`OK`], [`DEGRADED`] or [`OFF`].
    pub state: String,
    /// Why it is not `ok`, in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default)]
    pub log: String,
    /// The newest number. 0: no event yet.
    #[serde(default)]
    pub head: u64,
    /// The oldest number kept. 0: no event.
    #[serde(default)]
    pub oldest: u64,
    /// The file's size.
    #[serde(default)]
    pub bytes: u64,
    /// Free bytes on the disk that holds it. `None`: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free: Option<u64>,
    /// When the last commit ended, Unix ms. 0: none since the start.
    #[serde(default)]
    pub last_commit_at: u64,
    #[serde(default)]
    pub subs: Vec<SubStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// `None`: no ledger file, or a daemon that does not read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest: Option<IngestStatus>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One event of each kind, as version 1 writes it. A consumer written
    /// against this file reads every later skiffd.
    #[test]
    fn the_fixture_holds_one_event_of_each_kind_and_reads_back_the_same() {
        let text = include_str!("../tests/fixtures/events-v1.json");
        let raw: Vec<Value> = serde_json::from_str(text).unwrap();
        let events: Vec<LogEvent> = serde_json::from_str(text).unwrap();
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [DAEMON_STARTED, DAEMON_RELOADED, LOG_GAP, SESSION_CREATED, SESSION_RESTORED, SESSION_EXITED, SESSION_REMOVED, TURN_ENDED, WAIT_BEGAN, WAIT_ENDED, TASK_CHANGED]
        );
        for (event, raw) in events.iter().zip(&raw) {
            assert_eq!(&serde_json::to_value(event).unwrap(), raw, "{}", event.kind);
            assert_eq!(event.v, V);
        }
        // A field and a kind this version does not know are skipped, not refused.
        let later = r#"{"v":1,"id":"x","log":"l","seq":9,"at":1,"kind":"later.kind","session":null,"gen":null,"task":null,"data":{},"extra":true}"#;
        assert_eq!(serde_json::from_str::<LogEvent>(later).unwrap().kind, "later.kind");
    }

    #[test]
    fn a_kept_cursor_is_a_number_or_a_number_with_its_log_and_event() {
        assert_eq!(serde_json::from_str::<After>("7").unwrap(), After::Seq(7));
        let kept: After = serde_json::from_str(r#"{"log":"02c9","seq":7,"id":"01JE"}"#).unwrap();
        assert_eq!(kept, After::Kept { log: "02c9".into(), seq: 7, id: Some("01JE".into()) });
    }

    #[test]
    fn a_page_is_an_event_message_named_log() {
        let page = LogMessage::Log { sub: Some("watcher".into()), events: Vec::new() };
        assert_eq!(serde_json::to_string(&page).unwrap(), r#"{"event":"log","sub":"watcher","events":[]}"#);
    }
}

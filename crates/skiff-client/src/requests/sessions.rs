use crate::Client;
use anyhow::{anyhow, bail, Result};
use skiff_core::{protocol::{Envelope, InputOrigin, Request, Response, WorkspaceLoad}, session::{SessionId, SessionInfo, SessionSpec}};
use std::sync::atomic::Ordering;

/// The reply to a session list.
pub struct SessionList {
    pub sessions: Vec<SessionInfo>,
    pub workspace_load: Option<WorkspaceLoad>,
}

impl SessionList {
    /// `None`: a missing session means it closed. Else the one line that says
    /// why it does not. A daemon with no report may have lost sessions and
    /// not know, so it counts the same as a failed load: nothing closes.
    /// The line goes to a person's shell and to a Skipper's pane: the repair
    /// is the person's, and an agent only passes the line on. It names the
    /// file also when the error does not.
    pub fn gap(&self) -> Option<String> {
        match &self.workspace_load {
            Some(WorkspaceLoad::Loaded) => None,
            Some(WorkspaceLoad::Failed { error }) => {
                let file = skiff_core::state::workspace_path().display().to_string();
                let file = if error.contains(&file) { String::new() } else { format!(" (file {file})") };
                Some(format!("skiffd could not load its workspace{file}: {error}. No task closes for a missing session. An agent tells the person, and does not repair this. The person clears the fault, or repairs or removes the file, then restarts skiffd"))
            }
            None => Some("this skiffd is older and does not report its workspace load. No task closes for a missing session until it updates".into()),
        }
    }
}

impl Client {
    pub async fn daemon_metrics(&self) -> Result<skiff_core::protocol::DaemonMetrics> {
        match self.request(Request::DaemonMetrics).await? {
            Response::DaemonMetrics { metrics } => Ok(metrics),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }
    pub async fn list_sessions(&self) -> Result<Vec<SessionInfo>> {
        Ok(self.session_list().await?.sessions)
    }

    /// The sessions, with the daemon's report on them. A reader that takes a
    /// missing session as closed uses this.
    pub async fn session_list(&self) -> Result<SessionList> {
        match self.request(Request::ListSessions).await? {
            Response::Sessions { sessions, workspace_load } => Ok(SessionList { sessions, workspace_load }),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    pub async fn create_session(&self, spec: SessionSpec) -> Result<SessionInfo> {
        match self.request(Request::CreateSession { spec }).await? {
            Response::Session { session } => Ok(session),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// Finds or starts the Skiff agent's session. See [`Request::Coordinator`].
    /// `None` when `spec` is `None` and no coordinator lives.
    pub async fn coordinator(&self, ask: Coordinator) -> Result<Option<Coordinated>> {
        let req = Request::Coordinator { spec: ask.spec, start: ask.start, resume: ask.resume, expect: ask.expect };
        match self.request(req).await? {
            Response::Coordinator { session, created, typed } => Ok(Some(Coordinated { session, created, typed })),
            Response::Sessions { .. } => Ok(None),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    pub async fn write(&self, session: &str, data: Vec<u8>, origin: InputOrigin) -> Result<()> {
        self.expect_ok(Request::Write {
            session: session.to_string(),
            data,
            paste: false,
            origin,
            reply: None,
        })
        .await
    }

    /// Writes `data` as a paste. See [`Request::Write`].
    pub async fn paste(&self, session: &str, data: Vec<u8>, origin: InputOrigin) -> Result<()> {
        self.expect_ok(Request::Write {
            session: session.to_string(),
            data,
            paste: true,
            origin,
            reply: None,
        })
        .await
    }

    /// Types `data`, and with `enter` presses Enter, only if the session
    /// took no input since its `input_gen` was `expect`. See
    /// [`Request::Submit`]. `false`: refused, nothing typed.
    pub async fn submit(&self, session: &str, data: Vec<u8>, paste: bool, enter: bool, expect: u64) -> Result<bool> {
        Ok(self.submit_gated(session, data, paste, enter, expect, skiff_core::session::Gate::None).await?.is_none())
    }

    /// [`Self::submit`], only if the session's state passes `gate` at the
    /// moment skiffd types. `Some`: refused, nothing typed, and why.
    pub async fn submit_gated(
        &self,
        session: &str,
        data: Vec<u8>,
        paste: bool,
        enter: bool,
        expect: u64,
        gate: skiff_core::session::Gate,
    ) -> Result<Option<skiff_core::session::Refusal>> {
        let req = Request::Submit {
            session: session.to_string(),
            data,
            paste,
            enter,
            expect,
            gate,
        };
        match self.request(req).await? {
            Response::Ok => Ok(None),
            Response::Refused { why } => Ok(Some(why)),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// Queues input and returns at once. Calls from one thread reach the PTY
    /// in call order. The reply has no waiter, so the reader drops it.
    pub fn write_now(&self, session: &str, data: Vec<u8>, origin: InputOrigin) -> Result<()> {
        self.input_now(session, data, false, origin)
    }

    /// [`Self::write_now`], or as a paste. See [`Request::Write`].
    pub fn input_now(&self, session: &str, data: Vec<u8>, paste: bool, origin: InputOrigin) -> Result<()> {
        self.queue_input(session, data, paste, origin, None)
    }

    /// Keys from a terminal with a separate reply channel. A function key
    /// can encode exactly the same bytes as a cursor report.
    pub fn keys_now(&self, session: &str, data: Vec<u8>, paste: bool) -> Result<()> {
        self.queue_input(session, data, paste, InputOrigin::Terminal, Some(false))
    }

    /// Only the terminal emulator's answers, never text from the keyboard.
    pub fn reply_now(&self, session: &str, data: Vec<u8>) -> Result<()> {
        self.queue_input(session, data, false, InputOrigin::Terminal, Some(true))
    }

    fn queue_input(&self, session: &str, data: Vec<u8>, paste: bool, origin: InputOrigin, reply: Option<bool>) -> Result<()> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = Request::Write {
            session: session.to_string(),
            data,
            paste,
            origin,
            reply,
        };
        // Input to a closed connection would vanish in its queue: refuse it.
        if self.is_closed() {
            return Err(anyhow!("skiffd connection closed"));
        }
        let mut line = serde_json::to_vec(&Envelope { id, request })?;
        line.push(b'\n');
        let limit = self.input_limit.load(Ordering::Relaxed);
        if limit > 0 && self.queued.load(Ordering::Relaxed) + line.len() > limit {
            return Err(crate::InputBusy(limit).into());
        }
        if self.send_line(line) {
            Ok(())
        } else {
            Err(anyhow!("skiffd connection closed"))
        }
    }

    pub async fn set_session_theme(&self, session: &str, theme: Option<String>) -> Result<SessionInfo> {
        let req = Request::SetSessionTheme {
            session: session.to_string(),
            theme,
        };
        match self.request(req).await? {
            Response::Session { session } => Ok(session),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    pub async fn rename_session(&self, session: &str, name: &str) -> Result<SessionInfo> {
        let req = Request::RenameSession {
            session: session.to_string(),
            name: name.to_string(),
        };
        match self.request(req).await? {
            Response::Session { session } => Ok(session),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// Takes a project or fleet Skipper over: see [`Request::Retire`].
    pub async fn retire(&self, session: &str) -> Result<()> {
        self.expect_ok(Request::Retire { session: session.to_string() }).await
    }

    /// The agent's folder moved: see [`Request::Refolder`].
    pub async fn refolder(&self, from: &std::path::Path, to: &std::path::Path) -> Result<()> {
        self.expect_ok(Request::Refolder { from: from.to_path_buf(), to: to.to_path_buf() }).await
    }

    /// A fleet's rename: see [`Request::Rescope`].
    pub async fn rescope(&self, session: &str, scope: &str, name: &str) -> Result<SessionInfo> {
        let req = Request::Rescope { session: session.to_string(), scope: scope.to_string(), name: name.to_string() };
        match self.request(req).await? {
            Response::Session { session } => Ok(session),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    pub async fn resize(&self, session: &str, cols: u16, rows: u16) -> Result<()> {
        self.expect_ok(Request::Resize {
            session: session.to_string(),
            cols,
            rows,
        })
        .await
    }

    pub async fn subscribe(&self, session: &str) -> Result<()> {
        self.expect_ok(Request::Subscribe {
            session: session.to_string(),
        })
        .await
    }

    pub async fn unsubscribe(&self, session: &str) -> Result<()> {
        self.outputs.lock().unwrap().remove(session);
        self.expect_ok(Request::Unsubscribe {
            session: session.to_string(),
        })
        .await
    }

    /// The session's last `rows` rows of text, without the agent's input box.
    pub async fn screen(&self, session: &str, rows: u16) -> Result<Vec<String>> {
        match self.request(Request::Screen { session: session.to_string(), rows }).await? {
            Response::Screen { lines } => Ok(lines),
            Response::Error { message } => bail!(message),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// The session's pane has the keys. Clears its unread flag and agent exit.
    /// Sets the session waiting for the person, with `cause`. See
    /// [`Request::NeedsYou`].
    pub async fn needs_you(&self, session: &str, cause: &str) -> Result<()> {
        self.expect_ok(Request::NeedsYou {
            session: session.to_string(),
            cause: cause.to_string(),
        })
        .await
    }

    /// Ends a wait that a send set, and types nothing. See
    /// [`Request::Unblock`].
    pub async fn unblock(&self, session: &str) -> Result<()> {
        self.expect_ok(Request::Unblock {
            session: session.to_string(),
        })
        .await
    }

    pub async fn seen(&self, session: &str) -> Result<()> {
        self.expect_ok(Request::Seen {
            session: session.to_string(),
        })
        .await
    }

    pub async fn kill(&self, session: &SessionId) -> Result<()> {
        self.expect_ok(Request::Kill {
            session: session.clone(),
        })
        .await
    }
}

/// A [`Client::coordinator`] request. See [`Request::Coordinator`].
#[derive(Default, Debug, Clone)]
pub struct Coordinator {
    pub spec: Option<SessionSpec>,
    pub start: Option<String>,
    pub resume: Option<String>,
    pub expect: Option<u64>,
}

/// The coordinator, and what the request did to it.
#[derive(Debug, Clone)]
pub struct Coordinated {
    pub session: SessionInfo,
    /// It started now.
    pub created: bool,
    /// A start or resume line went into its shell now.
    pub typed: bool,
}

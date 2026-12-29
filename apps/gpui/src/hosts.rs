//! Remote Hosts, as the desktop app's `app/hosts.ts`, `app/connections.ts` and
//! `src-tauri/src/hosts.rs` have them: the known Hosts of `hosts.toml`, the
//! Host this window shows, and the link to it.
//!
//! The window shows one Host at a time. Every session action goes to
//! `Workspace::connection`, and that connection is the shown Host's: a pick
//! of another Host replaces it only after the other Host answered as itself.
//! A try that fails changes nothing, so the name in the top bar is always the
//! Host that takes the actions. While a remote Host's link is down, its
//! connection is closed: an action fails, and none goes to this computer.
//!
//! A remote Host's projects, files, Ledger and Skippers are on that Host.
//! This client has no data link to it, so `daemon::Scope::Remote` shows none
//! and refuses the commands that would use this computer's files in their place.
mod link;
mod panel;
pub mod store;

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::Context;
use skiff_client::host::{
    check::Report,
    known::{self, KnownHost},
    ssh::SshOptions,
    ssh_config::{Alias, Resolved},
};
use skiff_host_api::HostId;

use crate::{
    Workspace,
    daemon::{self, Command, Connection, Update},
    launch::{Launch, Mode},
    peek,
};

/// A test run's own `ssh` program: a stub that needs no network. Read in
/// test mode only, so the app the person runs always uses the system's ssh.
const TEST_SSH: &str = "SKIFF_GPUI_TEST_SSH";

/// What this app run learned about one Host. Nothing here is stored.
#[derive(Default, Clone)]
pub struct Memo {
    /// The last check or connection passed. None: no check yet.
    pub ok: Option<bool>,
    /// skiffd's socket there, from the last connection or check.
    pub socket: Option<String>,
    /// The Skiff version there, from the last check.
    pub skiff: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Failed,
}

/// A connection the window tries to move to.
pub struct Attempt {
    /// The Host, by id. None: this computer.
    pub to: Option<String>,
    pub phase: Phase,
    /// The progress of this try, then why it failed.
    pub lines: Vec<String>,
    pub since: Instant,
    /// When the next try starts. None: no next try.
    pub next: Option<Instant>,
    wait: Duration,
    /// The count of this try: the answer of an older one is dropped.
    n: u64,
    /// The Host answered with this identity, which is not its pin.
    pub received: Option<HostId>,
}

/// The Add and Edit form of Settings › Hosts. Its texts are the fields'.
pub struct Form {
    /// The Host in edit. None: a new Host.
    pub id: Option<String>,
    /// Other server…: the fields show in place of the SSH config list.
    pub typing: bool,
    pub error: Option<String>,
    pub busy: bool,
    /// What `ssh -G` makes of the fields: the fields it is for, the words, and a fault.
    pub line: (String, String, bool),
    pub resolved: Option<Resolved>,
}

/// A Host's check list.
pub struct Check {
    pub id: String,
    pub report: Option<Report>,
    pub error: Option<String>,
    /// The count of this run: the answer of an older one is dropped.
    pub n: u64,
}

/// What Settings › Hosts shows.
#[derive(Default)]
pub enum Page {
    #[default]
    List,
    Form(Form),
    Check(Check),
}

pub struct State {
    /// The Hosts of `hosts.toml`, as last read.
    pub known: Vec<KnownHost>,
    /// The file's text at the last read.
    stamp: Option<String>,
    /// The remote Host this window shows, by id. None: this computer.
    pub shown: Option<String>,
    /// The shown Host's link is down.
    pub down: bool,
    pub attempt: Option<Attempt>,
    tries: u64,
    /// The count of the connection in use. Updates of an older one are dropped.
    pub generation: u64,
    memo: HashMap<String, Memo>,
    /// The Hosts panel is open.
    pub panel: bool,
    pub page: Page,
    /// The aliases of this computer's ssh config, for the Add list.
    pub aliases: Vec<Alias>,
    /// The fault of the last change in the list.
    pub error: Option<String>,
    file: PathBuf,
    options: SshOptions,
    /// This computer's daemon: its socket, the person's project list, and the mode.
    local: (PathBuf, PathBuf, Mode),
    /// This run started this computer's daemon.
    started: bool,
}

impl State {
    pub fn new(launch: &Launch) -> Self {
        let mut options = SshOptions::default();
        if launch.mode == Mode::Test
            && let Some(stub) = std::env::var_os(TEST_SSH)
        {
            options.program = stub.into();
        }
        Self {
            known: Vec::new(),
            stamp: None,
            shown: None,
            down: false,
            attempt: None,
            tries: 0,
            generation: 0,
            memo: HashMap::new(),
            panel: false,
            page: Page::List,
            aliases: Vec::new(),
            error: None,
            file: known::path(),
            options,
            local: (launch.socket.clone(), launch.inventory.clone(), launch.mode),
            started: launch.started.is_some(),
        }
    }

    pub fn find(&self, id: &str) -> Option<&KnownHost> {
        self.known.iter().find(|h| h.id == id)
    }

    pub fn memo(&self, id: &str) -> Memo {
        self.memo.get(id).cloned().unwrap_or_default()
    }

    pub fn file(&self) -> PathBuf {
        self.file.clone()
    }

    pub fn options(&self) -> SshOptions {
        self.options.clone()
    }

    /// The try to reach Host `id`, if one runs or waits.
    pub fn attempt_to(&self, id: Option<&str>) -> Option<&Attempt> {
        self.attempt.as_ref().filter(|a| a.to.as_deref() == id)
    }

    /// The window shows Host `id`, and its link is up.
    pub fn up(&self, id: Option<&str>) -> bool {
        self.shown.as_deref() == id && !self.down
    }
}

/// Follows `hosts.toml` as it changes, by this app or by hand, so the Hosts
/// panel and Settings › Hosts show it. The first read connects the Host the
/// file names as shown.
pub fn watch(cx: &mut Context<Workspace>) {
    cx.spawn(async move |this, cx| {
        let mut first = true;
        loop {
            let alive = this.update(cx, |view, cx| {
                view.hosts_read(first, cx);
            });
            if alive.is_err() {
                break;
            }
            first = false;
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
        }
    })
    .detach();
}

impl Workspace {
    /// The window shows a remote Host: this computer's projects, files,
    /// Ledger and Skippers are not its data.
    pub fn remote(&self) -> bool {
        self.hosts.shown.is_some()
    }

    /// The gate of an action that reads or sends this computer's files,
    /// folders or settings. While a remote Host shows, the action does not
    /// run and the window says so. True: stop.
    pub fn local_only(&mut self, what: &str) -> bool {
        let Some(id) = self.hosts.shown.clone() else {
            return false;
        };
        let name = self.host_label(Some(&id));
        self.error = Some(format!("{what} of {name} are not available in this app."));
        true
    }

    /// A new session on a remote Host starts only in a folder of that Host:
    /// the folder of one of its sessions or of one of its groups. A path of
    /// this computer never goes to it.
    pub fn folder_of_host(&self, cwd: &std::path::Path) -> bool {
        !self.remote()
            || self.screens.iter().any(|s| s.info.cwd == cwd)
            || self.connection.groups.iter().any(|g| {
                g.cwd
                    .as_ref()
                    .is_some_and(|c| std::path::Path::new(c) == cwd)
            })
    }

    /// This computer's label: "This computer (thr0w-deb)".
    pub fn local_host_name(&self) -> String {
        if self.host.is_empty() {
            "This computer".to_owned()
        } else {
            format!("This computer ({})", self.host)
        }
    }

    /// A Host's shown name. `None`: this computer.
    pub fn host_label(&self, id: Option<&str>) -> String {
        match id {
            None => self.local_host_name(),
            Some(id) => self
                .hosts
                .find(id)
                .map_or_else(|| id.to_owned(), |h| h.name.clone()),
        }
    }

    /// The name of the Host this window shows.
    pub fn shown_host_name(&self) -> String {
        self.host_label(self.hosts.shown.as_deref())
    }

    /// Reads `hosts.toml` when its text changed. A shown Host that is not in
    /// the list any more gives way to this computer.
    fn hosts_read(&mut self, first: bool, cx: &mut Context<Self>) {
        let text = std::fs::read_to_string(&self.hosts.file).ok();
        if !first && text == self.hosts.stamp {
            return;
        }
        self.hosts.stamp = text;
        let file = match known::load(&self.hosts.file) {
            Ok(file) => file,
            Err(e) => {
                self.hosts.error = Some(format!("hosts.toml: {e}"));
                cx.notify();
                return;
            }
        };
        self.hosts.known = file.hosts;
        let gone = |id: &Option<String>| {
            id.as_deref()
                .is_some_and(|id| !self.hosts.known.iter().any(|h| h.id == id))
        };
        if gone(&self.hosts.shown) || self.hosts.attempt.as_ref().is_some_and(|a| gone(&a.to)) {
            self.host_pick(None, cx);
        } else if first && let Some(id) = file.selected.filter(|id| self.hosts.find(id).is_some()) {
            self.host_pick(Some(id), cx);
        }
        cx.notify();
    }

    /// Reads the file again now, after a change this window made.
    pub fn hosts_reload(&mut self, cx: &mut Context<Self>) {
        self.hosts.stamp = None;
        self.hosts_read(false, cx);
    }

    /// Notes how the last check or connection of a Host went.
    pub fn host_note(&mut self, id: &str, change: impl FnOnce(&mut Memo)) {
        change(self.hosts.memo.entry(id.to_owned()).or_default());
    }

    /// Shows another Host in this window, once it answers. `None`: this computer.
    pub fn host_pick(&mut self, to: Option<String>, cx: &mut Context<Self>) {
        if self.hosts.up(to.as_deref()) {
            // The Host is shown: a try for another one ends.
            self.hosts.attempt = None;
            cx.notify();
            return;
        }
        self.hosts.tries += 1;
        self.hosts.attempt = Some(Attempt {
            to,
            phase: Phase::Connecting,
            lines: Vec::new(),
            since: Instant::now(),
            next: None,
            wait: Duration::from_secs(1),
            n: self.hosts.tries,
            received: None,
        });
        self.host_try(cx);
        cx.notify();
    }

    /// Cancel on a Host's row: its try ends. A shown Host whose link is down
    /// gives way to this computer.
    pub fn host_cancel(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.hosts.attempt.take() else {
            return;
        };
        if self.hosts.down && a.to == self.hosts.shown && a.to.is_some() {
            self.host_pick(None, cx);
        }
        cx.notify();
    }

    /// Try again on a failed Host.
    pub fn host_retry(&mut self, cx: &mut Context<Self>) {
        let Some(a) = &mut self.hosts.attempt else {
            return;
        };
        if a.phase != Phase::Failed {
            return;
        }
        self.hosts.tries += 1;
        a.n = self.hosts.tries;
        a.phase = Phase::Connecting;
        a.since = Instant::now();
        a.lines.clear();
        a.next = None;
        a.received = None;
        self.host_try(cx);
        cx.notify();
    }

    /// One try of the current attempt, off the window's thread.
    fn host_try(&mut self, cx: &mut Context<Self>) {
        let Some(a) = &self.hosts.attempt else { return };
        let (n, to) = (a.n, a.to.clone());
        let since = a.since;
        let owner = peek::owner_id();
        let (lines, said) = async_channel::unbounded::<String>();
        let (socket, inventory, mode) = self.hosts.local.clone();
        let host = to.as_deref().and_then(|id| self.hosts.find(id)).cloned();
        let known_socket = to.as_deref().and_then(|id| self.hosts.memo(id).socket);
        let (options, file) = (self.hosts.options(), self.hosts.file());
        let tried = self.rt.spawn(async move {
            match (to, host) {
                (None, _) => daemon::connect(socket, inventory, mode == Mode::Live, owner)
                    .await
                    .map(|(connection, updates)| link::Reached {
                        connection,
                        updates,
                        socket: None,
                    })
                    .map_err(|e| link::Failure {
                        message: format!("skiffd on this computer does not answer: {e}"),
                        received: None,
                    }),
                (Some(_), Some(host)) => {
                    let log = move |line: String| {
                        let _ = lines.try_send(line);
                    };
                    link::reach(host, known_socket, options, file, owner, log).await
                }
                (Some(_), None) => Err(link::Failure {
                    message: "That Host is not in the list any more.".into(),
                    received: None,
                }),
            }
        });
        // The lines of this try, as they come: "0.4 s  ssh -v devbox".
        cx.spawn(async move |this, cx| {
            while let Ok(line) = said.recv().await {
                let alive = this.update(cx, |view, cx| {
                    if let Some(a) = view.hosts.attempt.as_mut().filter(|a| a.n == n) {
                        let at = since.elapsed().as_secs_f32();
                        a.lines.push(format!("{at:.1} s  {line}"));
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = match tried.await {
                Ok(result) => result,
                Err(e) => Err(link::Failure {
                    message: e.to_string(),
                    received: None,
                }),
            };
            let _ = this.update(cx, |view, cx| {
                view.host_tried(n, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A try ended. An answer for a try the person left is dropped: its
    /// connection closes with it.
    fn host_tried(
        &mut self,
        n: u64,
        result: Result<link::Reached, link::Failure>,
        cx: &mut Context<Self>,
    ) {
        let Some(a) = self.hosts.attempt.as_mut().filter(|a| a.n == n) else {
            return;
        };
        let to = a.to.clone();
        match result {
            Ok(reached) => {
                if let Some(id) = &to {
                    let socket = reached.socket.clone();
                    self.host_note(id, |m| {
                        m.ok = Some(true);
                        m.socket = socket.or(m.socket.take());
                    });
                }
                self.host_swap(to, reached.connection, reached.updates, cx);
            }
            Err(failure) => {
                a.phase = Phase::Failed;
                a.lines.push(failure.message);
                // A Host with another identity gets no more tries until the person accepts it.
                a.next = failure.received.is_none().then(|| Instant::now() + a.wait);
                a.received = failure.received;
                let wait = a.wait;
                a.wait = (wait * 2).min(Duration::from_secs(30));
                if let Some(id) = &to {
                    self.host_note(id, |m| m.ok = Some(false));
                }
                if self
                    .hosts
                    .attempt
                    .as_ref()
                    .is_some_and(|a| a.next.is_some())
                {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |view, cx| {
                            let waits = view
                                .hosts
                                .attempt
                                .as_ref()
                                .is_some_and(|a| a.n == n && a.phase == Phase::Failed);
                            if waits {
                                view.host_retry(cx);
                            }
                        });
                    })
                    .detach();
                }
            }
        }
    }

    /// The window moves to a Host that answered. What it showed of the Host
    /// before goes: its sessions, its groups, its projects and its agents.
    fn host_swap(
        &mut self,
        to: Option<String>,
        mut connection: Connection,
        updates: async_channel::Receiver<Update>,
        cx: &mut Context<Self>,
    ) {
        let reconnect = self.hosts.down && self.hosts.shown == to;
        let previous = reconnect.then(|| (self.active.clone(), self.group.clone()));
        self.hosts.generation += 1;
        let generation = self.hosts.generation;
        // What is open belongs to the Host the window leaves.
        self.close_preview();
        self.menu = None;
        self.ctx = None;
        self.renaming = None;
        self.confirm = None;
        self.skipper_wanted = None;
        self.find = None;
        self.starting.clear();
        self.pending_group = None;
        self.maximized = None;
        self.group = None;
        self.admiral_wanted = false;
        self.just_added = None;
        self.error = None;
        let sessions = std::mem::take(&mut connection.sessions);
        let groups = connection.groups.clone();
        self.socket = match to.as_deref().and_then(|id| self.hosts.find(id)) {
            Some(h) => match self.hosts.memo(&h.id).socket {
                Some(socket) => format!("{}:{socket}", h.destination),
                None => h.destination.clone(),
            },
            None => self.hosts.local.0.display().to_string(),
        };
        self.started = to.is_none() && self.hosts.started;
        // The old connection closes here: its tasks end, and its forward with them.
        self.connection = connection;
        self.agents = None;
        self.apply(Update::Projects(Vec::new(), Vec::new(), Vec::new()), cx);
        self.apply(Update::Sessions(sessions), cx);
        self.apply(Update::Groups(groups), cx);
        self.active = self.screens.first().map(|s| s.info.id.clone());
        if let Some((Some(id), group)) = previous
            && self.find(&id).is_some()
        {
            self.group = group.filter(|gid| {
                self.connection
                    .groups
                    .iter()
                    .any(|g| g.id == *gid && g.layout.sessions().contains(&id))
            });
            self.active = Some(id);
        }
        self.current = self.active.as_ref().map(|id| format!("session:{id}"));
        self.selected_project = None;
        self.hosts.shown = to.clone();
        self.hosts.down = false;
        self.hosts.attempt = None;
        // Reconnecting the same Host must not change the saved selection.
        if !reconnect {
            let file = self.hosts.file();
            let stored = store::update(&file, |hosts| {
                hosts.selected = to;
                Ok(())
            });
            if let Err(e) = stored {
                self.hosts.error = Some(format!("hosts.toml: {e}"));
            }
            self.hosts.stamp = std::fs::read_to_string(&file).ok();
        }
        self.settings_reread(cx);
        cx.spawn(async move |this, cx| {
            while let Ok(update) = updates.recv().await {
                let current = this.update(cx, |view, cx| {
                    if view.hosts.generation != generation {
                        return false;
                    }
                    view.apply(update, cx);
                    cx.notify();
                    true
                });
                if !matches!(current, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        // Branches and worktrees change outside: read the projects again now and then.
        let refresh = self.connection.commands.clone();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(20))
                    .await;
                if refresh.send(Command::Projects).await.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// The link to the shown Host ended. The window keeps the Host and
    /// tries it again: 1 s, then twice as long each time, up to 30 s.
    pub fn host_lost(&mut self, cx: &mut Context<Self>) {
        let shown = self.hosts.shown.clone();
        if self.hosts.down {
            return;
        }
        self.hosts.down = true;
        if let Some(id) = &shown {
            self.host_note(id, |m| m.ok = Some(false));
        }
        self.error = Some(format!(
            "The link to {} ended.",
            self.host_label(shown.as_deref())
        ));
        // A try for another Host stays: the person picked it.
        if self.hosts.attempt.is_none() {
            self.host_pick(shown, cx);
        }
        cx.notify();
    }

    /// The person accepts the identity the Host answered with: it becomes the
    /// one this Host must report, and the Host is tried again.
    pub fn host_accept_identity(&mut self, id: &str, cx: &mut Context<Self>) {
        let received = self
            .hosts
            .attempt_to(Some(id))
            .and_then(|a| a.received.clone());
        let Some(received) = received else {
            self.hosts.error = Some("This Host reported no new identity to accept.".into());
            return;
        };
        match store::accept_identity(&self.hosts.file, id, &received) {
            Ok(()) => {
                self.hosts_reload(cx);
                self.host_retry(cx);
            }
            Err(e) => self.hosts.error = Some(e.to_string()),
        }
    }
}

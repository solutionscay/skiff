//! Each accepted Host owns one session stream and one view. A generation
//! identifies one connection, including while another Host has focus.
use crate::i18n;
mod sidebar;
mod views;
pub use sidebar::HostAction;
pub(crate) use views::host_fields;
mod link;
mod managed;
pub(crate) use managed::{managed_updates_enabled, set_managed_updates_enabled};
mod place;
mod panel;
mod restart;
pub(crate) mod recovery;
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
    daemon::{self, Command, Update},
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
    pub update: bool,
    pub key: Option<skiff_client::host::keys::Installed>,
    pub linger_refused: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Failed,
}

/// One endpoint’s current connection attempt and retry timer.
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
    task: Option<tokio::task::AbortHandle>,
    /// The count of this try: the answer of an older one is dropped.
    pub(crate) n: u64,
    /// The Host answered with this identity, which is not its pin.
    pub received: Option<HostId>,
    tried: Option<KnownHost>,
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
    pub recovery: recovery::Recovery,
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
    pub skippers: crate::side::skippers::List,
    pub(crate) restart: restart::State,
    /// The Hosts of `hosts.toml`, as last read.
    pub known: Vec<KnownHost>,
    /// The file's text at the last read.
    stamp: Option<String>,
    reload: u64,
    /// The remote Host this window shows, by id. None: this computer.
    pub shown: Option<String>,
    /// The shown Host's link is down.
    pub down: bool,
    pub attempts: HashMap<Option<String>, Attempt>,
    parked: HashMap<Option<String>, Box<views::View>>,
    pub folded: std::collections::HashSet<Option<String>>,
    visits: Vec<Option<String>>,
    pub background: bool,
    pub navigation: Vec<(u64, String)>,
    restore_remote_only: bool,
    places: place::Places,
    tries: u64,
    /// The count of the connection in use. Updates of an older one are dropped.
    pub generation: u64,
    memo: HashMap<String, Memo>,
    /// The Hosts panel is open.
    pub panel: bool,
    cell_focus: std::cell::OnceCell<gpui::FocusHandle>,
    panel_focus: std::cell::OnceCell<gpui::FocusHandle>,
    panel_timer: Option<gpui::Task<()>>,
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
        managed::warm();
        let mut options = SshOptions::default();
        if launch.mode == Mode::Test
            && let Some(stub) = std::env::var_os(TEST_SSH)
        {
            options.program = stub.into();
        }
        Self {
            restart: Default::default(),
            skippers: crate::side::skippers::List::load(),
            known: Vec::new(),
            stamp: None,
            reload: 0,
            shown: None,
            down: false,
            attempts: HashMap::new(),
            parked: HashMap::new(),
            folded: Default::default(),
            visits: vec![None],
            navigation: Vec::new(),
            background: false,
            restore_remote_only: false,
            places: Default::default(),
            tries: 0,
            generation: 0,
            memo: HashMap::new(),
            panel: false,
            cell_focus: Default::default(),
            panel_focus: Default::default(),
            panel_timer: None,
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
        self.attempts.get(&id.map(str::to_owned))
    }

    /// The Host has an accepted connection, focused or parked.
    pub fn up(&self, id: Option<&str>) -> bool {
        if self.shown.as_deref() == id {
            !self.down
        } else {
            self.parked
                .get(&id.map(str::to_owned))
                .is_some_and(|v| !v.down)
        }
    }
}

struct Snapshot {
    text: Option<String>,
    file: Result<known::Hosts, String>,
    restore: Option<(Vec<Option<String>>, Option<String>)>,
}

impl Snapshot {
    fn read(path: &std::path::Path, first: bool, stamp: Option<&str>) -> Option<Self> {
        let (text, file) = match std::fs::read_to_string(path) {
            Ok(text) => {
                if !first && stamp == Some(&text) {
                    return None;
                }
                let file = toml::from_str(&text).map_err(|e| e.to_string());
                (Some(text), file)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (None, Ok(known::Hosts::default()))
            }
            Err(e) => (stamp.map(str::to_owned), Err(e.to_string())),
        };
        let restore = if first && let Ok(hosts) = &file {
            let ids = std::fs::read(path.with_file_name("connected-hosts.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_else(|| vec![None, hosts.selected.clone()]);
            Some((ids, crate::store::get(place::HOST)))
        } else {
            None
        };
        Some(Self {
            text,
            file,
            restore,
        })
    }
}

/// One outstanding read. A reload after an explicit edit supersedes it.
pub fn watch(cx: &mut Context<Workspace>) {
    cx.spawn(async move |this, cx| {
        let mut first = true;
        loop {
            let Ok((path, stamp, reload)) = this.update(cx, |view, _| {
                (
                    view.hosts.file(),
                    view.hosts.stamp.clone(),
                    view.hosts.reload,
                )
            }) else {
                break;
            };
            let snapshot = cx
                .background_executor()
                .spawn(async move { Snapshot::read(&path, first, stamp.as_deref()) })
                .await;
            let Ok(()) = this.update(cx, |view, cx| {
                if reload == view.hosts.reload {
                    if let Some(snapshot) = snapshot
                        && (first || snapshot.text != view.hosts.stamp || snapshot.file.is_err())
                    {
                        let valid = snapshot.file.is_ok();
                        view.apply_hosts(snapshot, cx);
                        if valid {
                            view.prune_polled_pins(cx);
                            first = false;
                        }
                    }
                }
            }) else {
                break;
            };
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
        }
    })
    .detach();
}

impl Workspace {
    /// The current render or action belongs to an SSH endpoint.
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
        self.error = Some(i18n::unavailable(what, &name));
        true
    }

    /// Only a worktree, session or group on this Host can supply the folder.
    pub fn folder_of_host(&self, cwd: &std::path::Path) -> bool {
        !self.remote()
            || self
                .projects
                .iter()
                .flat_map(|p| &p.worktrees)
                .any(|w| w.path == cwd)
            || self.screens.iter().any(|s| s.info.cwd == cwd)
            || self.connection.groups.iter().any(|g| {
                g.cwd
                    .as_ref()
                    .is_some_and(|c| std::path::Path::new(c) == cwd)
            })
    }

    /// This computer's label: "This computer (devbox)".
    pub fn local_host_name(&self) -> String {
        if self.host.is_empty() {
            i18n::tr("hosts.thisComputer").to_owned()
        } else {
            i18n::arg("hosts.thisComputerName", "name", &self.host)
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
    fn apply_hosts(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.hosts.reload += 1;
        self.hosts.stamp = snapshot.text;
        let file = match snapshot.file {
            Ok(file) => file,
            Err(e) => {
                let error = format!("hosts.toml: {e}");
                if self.hosts.error.as_ref() != Some(&error) {
                    self.hosts.error = Some(error);
                    cx.notify();
                }
                return;
            }
        };
        self.hosts.known = file.hosts;
        if let Some((ids, focused)) = snapshot.restore {
            // Keep a usable connection until at least one saved Host answers.
            self.hosts.restore_remote_only = !ids.contains(&None)
                && ids.iter().flatten().any(|id| self.hosts.find(id).is_some());
            self.hosts.places.wanted = focused.filter(|host| {
                ids.iter().flatten().any(|id| self.hosts.find(id)
                    .is_some_and(|h| h.host_id.as_ref() == Some(host)))
            });
            self.hosts.places.ready = true;
            for id in ids.into_iter().flatten() {
                if self.hosts.find(&id).is_some() {
                    self.host_pick(Some(id), cx);
                }
            }
        } else {
            let gone: Vec<_> = self
                .hosts
                .parked
                .keys()
                .chain(self.hosts.attempts.keys())
                .chain([&self.hosts.shown])
                .filter(|id| {
                    id.as_deref()
                        .is_some_and(|id| self.hosts.find(id).is_none())
                })
                .cloned()
                .collect();
            for id in gone {
                self.host_disconnect(id, cx);
            }
        }
        cx.notify();
    }

    // Removing a Host during a poll must not wait for the preference lock.
    fn prune_polled_pins(&mut self, cx: &mut Context<Self>) {
        use crate::side::skippers::Pin;
        let ids: Vec<_> = self.hosts.known.iter().map(|h| h.id.clone()).collect();
        let pins = &mut self.hosts.skippers.pins;
        let before = pins.len();
        pins.retain(|(id, _)| id.as_ref().is_none_or(|id| ids.contains(id)));
        if pins.len() == before {
            return;
        }
        let path = self.hosts.file();
        let (tx, rx) = tokio::sync::oneshot::channel();
        crate::store::PREFERENCES.submit(move || {
            let result = crate::store::update("skipper_pins", |old| {
                // A Host may have been added again while the lock was held elsewhere.
                let hosts = known::load(&path)?;
                let mut pins: Vec<Pin> = serde_json::from_str(old.unwrap_or("[]"))?;
                pins.retain(|(id, _)| id.as_deref().is_none_or(|id| hosts.find(id).is_some()));
                Ok(Some(serde_json::to_string(&pins)?))
            });
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => view.error = Some(e.to_string()),
                    Err(e) => view.error = Some(e.to_string()),
                }
                // Another pin edit can finish before this callback.
                if let Some(text) = crate::store::get("skipper_pins")
                    && let Ok(pins) = serde_json::from_str(&text)
                {
                    view.hosts.skippers.pins = pins;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the file again now, after a change this window made.
    pub fn hosts_reload(&mut self, cx: &mut Context<Self>) {
        // Settings callers use the new entry immediately, before returning.
        if let Some(snapshot) = Snapshot::read(&self.hosts.file, false, None) {
            self.apply_hosts(snapshot, cx);
            self.prune_pins();
        }
    }

    /// Notes how the last check or connection of a Host went.
    pub fn host_note(&mut self, id: &str, change: impl FnOnce(&mut Memo)) {
        change(self.hosts.memo.entry(id.to_owned()).or_default());
    }

    pub(crate) fn image_host(&self) -> Option<std::sync::Arc<skiff_client::host::HostConnection>> {
        let endpoint = self.hosts.shown.as_deref()?;
        let live = self.connection.identity.as_ref()?;
        let file = known::load(&self.hosts.file).ok()?;
        let c = self.connection.data.as_ref()?;
        (file.find(endpoint)?.host_id.as_deref() == Some(live.as_str())
            && &c.hello().host.host_id == live
            && !c.is_closed())
        .then(|| c.clone())
    }

    pub fn clipboard_allowed(&self) -> bool {
        if self.hosts.down
            || self.hosts.background
            || !self.connection.matches_clipboard_route(self.remote())
        {
            return false;
        }
        let Some(endpoint) = &self.hosts.shown else {
            return true;
        };
        let Some(live) = &self.connection.identity else {
            return false;
        };
        known::load(&self.hosts.file)
            .is_ok_and(|file| file.find(endpoint).is_some_and(|h| h.clipboard_for(live)))
    }

    pub fn endpoints(&self) -> Vec<Option<String>> {
        std::iter::once(None)
            .chain(self.hosts.known.iter().map(|h| Some(h.id.clone())))
            .filter(|id| {
                *id == self.hosts.shown
                    || self.hosts.parked.contains_key(id)
                    || self.hosts.attempts.contains_key(id)
            })
            .collect()
    }

    fn remember_hosts(&mut self, cx: &mut Context<Self>) {
        if self.hosts.restore_remote_only {
            return;
        }
        let path = self.hosts.file.with_file_name("connected-hosts.json");
        let bytes = serde_json::to_vec(&self.endpoints()).unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        if !crate::store::DOCUMENTS.submit(move || {
            if let Err(e) = skiff_core::private_file::write(&path, bytes) {
                if tx.send(e.to_string()).is_err() {
                    eprintln!("skiff-gpui: save connected Hosts: {e}");
                }
            }
        }) {
            self.hosts.error = Some(std::io::Error::from(std::io::ErrorKind::BrokenPipe).to_string());
            return;
        }
        cx.spawn(async move |this, cx| {
            if let Ok(error) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    view.hosts.error = Some(error);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// All live trees contribute to the two top bar counts, even when folded.
    /// The newest wait comes first. A wait this client did not see begin, and
    /// an unread session, comes after, in the order the sessions started.
    pub fn attention(&self, waiting: bool) -> Vec<(u64, String)> {
        use skiff_core::session::SessionState;
        let mut rows = Vec::new();
        for id in self.endpoints() {
            if !self.hosts.up(id.as_deref()) {
                continue;
            }
            let (route, screens) = if id == self.hosts.shown {
                (self.hosts.generation, &self.screens)
            } else {
                let view = &self.hosts.parked[&id];
                (view.generation, &view.screens)
            };
            for screen in screens {
                let s = &screen.info;
                let wanted = if waiting {
                    s.state == SessionState::Waiting
                } else {
                    s.state == SessionState::Idle && s.unread
                };
                if wanted {
                    let began = if waiting { screen.wait_began() } else { None };
                    rows.push((route, s, began));
                }
            }
        }
        rows.sort_by(|(_, a, a_began), (_, b, b_began)| {
            b_began.cmp(a_began).then(a.started_at.cmp(&b.started_at))
        });
        rows.into_iter()
            .map(|(route, s, _)| (route, s.id.clone()))
            .collect()
    }

    pub fn can_disconnect(&self, id: &Option<String>) -> bool {
        self.hosts
            .visits
            .iter()
            .any(|other| other != id && self.hosts.up(other.as_deref()))
    }

    pub fn host_disconnect(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.hosts.restore_remote_only = false;
        if !self.can_disconnect(&id) {
            return;
        }
        if let Some(host) = id.as_deref().and_then(|id| self.hosts.find(id))
            && host.host_id == self.hosts.places.wanted
        {
            self.hosts.places.wanted = None;
        }
        if id == self.hosts.shown {
            let next = self
                .hosts
                .visits
                .iter()
                .rev()
                .find(|other| **other != id && self.hosts.up(other.as_deref()))
                .unwrap()
                .clone();
            self.focus_host(next);
        }
        if let Some(mut attempt) = self.hosts.attempts.remove(&id)
            && let Some(task) = attempt.task.take()
        {
            task.abort();
        }
        self.hosts.parked.remove(&id);
        self.hosts.folded.remove(&id);
        self.hosts.visits.retain(|v| *v != id);
        self.remember_hosts(cx);
        cx.notify();
    }

    fn exchange(&mut self, id: Option<String>) {
        if self.hosts.shown == id {
            return;
        }
        let mut other = self.hosts.parked.remove(&id).expect("accepted Host");
        other.exchange(self);
        let old = std::mem::replace(&mut self.hosts.shown, id);
        self.hosts.parked.insert(old, other);
    }

    /// The process of this computer's skiffd, with any Host on screen.
    pub fn local_daemon_pid(&self) -> Option<i32> {
        if self.remote() {
            self.hosts.parked.get(&None)?.connection.client.daemon_pid
        } else {
            self.connection.client.daemon_pid
        }
    }

    pub fn host_route(&self, id: &Option<String>) -> Option<u64> {
        if *id == self.hosts.shown {
            Some(self.hosts.generation)
        } else {
            self.hosts.parked.get(id).map(|v| v.generation)
        }
    }

    pub fn focus_route(&mut self, route: u64) -> bool {
        if self.hosts.generation == route {
            return !self.hosts.down;
        }
        let Some((id, _)) = self
            .hosts
            .parked
            .iter()
            .find(|(_, v)| v.generation == route)
        else {
            return false;
        };
        self.hosts.places.wanted = None;
        self.focus_host(id.clone());
        !self.hosts.down
    }

    fn focus_host(&mut self, id: Option<String>) {
        self.close_preview();
        self.ctx = None;
        self.bar = None;
        self.palette = None;
        self.renaming = None;
        self.confirm = None;
        self.dragging = None;
        self.divider = None;
        self.marked.clear();
        self.zoom_badge = None;
        self.input_focus = None;
        self.hosts.visits.retain(|v| *v != id);
        self.hosts.visits.push(id.clone());
        self.tree_selection = Default::default();
        self.exchange(id);
        self.tree_selection = Default::default();
        // The Skippers cursor can differ from the pane focused on this Host.
        if !self.skippers_view {
            self.resume_session_row();
        }
        self.menu_sent.clear();
        for s in &mut self.screens {
            s.requested = None;
        }
    }

    /// Scope a synchronous callback to the connection that requested it.
    /// Never redirect a late reply to a replacement with the same endpoint.
    pub fn with_host<T>(&mut self, route: u64, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
        if self.hosts.generation == route {
            return Some(f(self));
        }
        let (id, _) = self
            .hosts
            .parked
            .iter()
            .find(|(_, v)| v.generation == route)?;
        let shown = self.hosts.shown.clone();
        self.exchange(id.clone());
        self.hosts.background = true;
        let result = f(self);
        self.hosts.background = false;
        self.exchange(shown);
        Some(result)
    }

    pub fn host_pick(&mut self, to: Option<String>, cx: &mut Context<Self>) {
        if self.hosts.up(to.as_deref()) || self.hosts.attempts.contains_key(&to) {
            return;
        }
        self.hosts.tries += 1;
        self.hosts.attempts.insert(
            to.clone(),
            Attempt {
                to,
                phase: Phase::Connecting,
                lines: Vec::new(),
                since: Instant::now(),
                next: None,
                wait: Duration::from_secs(1),
                task: None,
                n: self.hosts.tries,
                received: None,
                tried: None,
            },
        );
        self.host_try(self.hosts.tries, cx);
        cx.notify();
    }

    pub fn host_retry(&mut self, n: u64, cx: &mut Context<Self>) {
        let Some(a) = self.hosts.attempts.values_mut().find(|a| a.n == n) else {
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
        self.host_try(self.hosts.tries, cx);
        cx.notify();
    }

    /// One try of the current attempt, off the window's thread.
    fn host_try(&mut self, n: u64, cx: &mut Context<Self>) {
        let Some(a) = self.hosts.attempts.values().find(|a| a.n == n) else {
            return;
        };
        let (n, to) = (a.n, a.to.clone());
        let since = a.since;
        let owner = peek::owner_id();
        let (lines, said) = async_channel::unbounded::<String>();
        let (socket, inventory, mode) = self.hosts.local.clone();
        let known_socket = to.as_deref().and_then(|id| self.hosts.memo(id).socket);
        let (options, file) = (self.hosts.options(), self.hosts.file());
        let tried = self.rt.spawn(async move {
            // Re-read the pin on every retry, even before the next poll.
            let host = if let Some(id) = to.clone() {
                let path = file.clone();
                tokio::task::spawn_blocking(move || known::load(&path).ok()?.find(&id).cloned())
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            let result = match (to, host.clone()) {
                (None, _) => daemon::connect(socket, inventory, mode.live(), owner)
                    .await
                    .map(|(connection, updates)| link::Reached {
                        connection,
                        updates,
                        socket: None,
                    })
                    .map_err(|e| link::Failure {
                        message: i18n::arg("gpui.localSilent", "e", &e),
                        received: None,
                    }),
                (Some(_), Some(host)) => {
                    let log = move |line: String| {
                        let _ = lines.try_send(line);
                    };
                    link::reach(host, known_socket, options, file, owner, log).await
                }
                (Some(_), None) => Err(link::Failure {
                    message: i18n::tr("gpui.hostGone").into(),
                    received: None,
                }),
            };
            (host, result)
        });
        if let Some(a) = self.hosts.attempts.values_mut().find(|a| a.n == n) {
            a.task = Some(tried.abort_handle());
        }
        // The lines of this try, as they come: "0.4 s  ssh -v devbox".
        cx.spawn(async move |this, cx| {
            while let Ok(line) = said.recv().await {
                let alive = this.update(cx, |view, cx| {
                    if let Some(a) = view.hosts.attempts.values_mut().find(|a| a.n == n) {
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
            let (host, result) = match tried.await {
                Ok(result) => result,
                Err(e) => (
                    None,
                    Err(link::Failure {
                        message: e.to_string(),
                        received: None,
                    }),
                ),
            };
            // Recheck the pin after connecting. A poll or Settings edit
            // during this read requires a fresh snapshot before acceptance.
            let snapshot = if result.is_ok() {
                loop {
                    let Ok(Some((path, reload))) = this.update(cx, |view, _| {
                        view.hosts.attempts.values().find(|a| a.n == n)?;
                        Some((view.hosts.file(), view.hosts.reload))
                    }) else {
                        return;
                    };
                    let snapshot = cx
                        .background_executor()
                        .spawn(async move { Snapshot::read(&path, false, None) })
                        .await;
                    let Ok(current) = this.update(cx, |view, _| view.hosts.reload) else {
                        return;
                    };
                    if current == reload {
                        break snapshot;
                    }
                }
            } else {
                None
            };
            let _ = this.update(cx, |view, cx| {
                if let Some(a) = view.hosts.attempts.values_mut().find(|a| a.n == n) {
                    a.tried = host;
                }
                view.host_tried(n, result, snapshot, cx);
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
        snapshot: Option<Snapshot>,
        cx: &mut Context<Self>,
    ) {
        let Some(a) = self.hosts.attempts.values_mut().find(|a| a.n == n) else {
            return;
        };
        let to = a.to.clone();
        let result = result.and_then(|reached| {
            // A silent local Ping yields a diagnostic connection on startup.
            // It has no inventory and cannot replace a disconnected view.
            if reached.connection.hung {
                return Err(link::Failure {
                    message: i18n::tr("gpui.hung").into(),
                    received: None,
                });
            }
            if let Some(id) = &to {
                let pin = snapshot.as_ref()
                    .and_then(|s| s.file.as_ref().ok()?.find(id)?.host_id.as_deref());
                if pin.is_none()
                    || pin != reached.connection.identity.as_ref().map(|h| h.as_str())
                {
                    return Err(link::Failure {
                        message: i18n::tr("gpui.identityChanged").into(),
                        received: None,
                    });
                }
            }
            let identity = &reached.connection.identity;
            if identity.is_some()
                && (self.hosts.shown != to && self.connection.identity == *identity
                    || self
                        .hosts
                        .parked
                        .iter()
                        .any(|(other, v)| *other != to && v.connection.identity == *identity))
            {
                return Err(link::Failure {
                    message: i18n::tr("gpui.hostConnected").into(),
                    received: None,
                });
            }
            Ok(reached)
        });
        match result {
            Ok(reached) => {
                if let Some(id) = &to {
                    let socket = reached.socket.clone();
                    self.host_note(id, |m| {
                        m.ok = Some(true);
                        if m.update && m.skiff.as_ref() != Some(&reached.connection.version) {
                            m.update = false;
                            m.skiff = None;
                        }
                        m.socket = socket.or(m.socket.take());
                    });
                }
                let tried = self.hosts.attempts.remove(&to).and_then(|a| a.tried);
                if let Some(snapshot) = snapshot {
                    self.apply_hosts(snapshot, cx);
                    self.prune_polled_pins(cx);
                }
                if let Some(host) = tried {
                    self.check_managed_update(host, n, &reached, cx);
                }
                self.host_connected(to, n, reached, cx);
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
                    .attempts
                    .get(&to)
                    .is_some_and(|a| a.next.is_some())
                {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |view, cx| view.host_retry(n, cx));
                    })
                    .detach();
                }
            }
        }
    }

    fn host_connected(
        &mut self,
        to: Option<String>,
        generation: u64,
        reached: link::Reached,
        cx: &mut Context<Self>,
    ) {
        let link::Reached {
            mut connection,
            updates,
            socket,
        } = reached;
        let label = match to.as_deref().and_then(|id| self.hosts.find(id)) {
            Some(h) => socket.map_or_else(
                || h.destination.clone(),
                |socket| format!("{}:{socket}", h.destination),
            ),
            None => self.hosts.local.0.display().to_string(),
        };
        let sessions = std::mem::take(&mut connection.sessions);
        let groups = connection.groups.clone();
        Self::listen_host(generation, updates, connection.commands.clone(), cx);
        let shown = self.hosts.shown.clone();
        let started = to.is_none() && self.hosts.started;
        let mut prior = None;
        if self.host_route(&to).is_some() {
            self.exchange(to.clone());
            if connection.identity.is_none() || self.connection.identity != connection.identity {
                let mut fresh = views::View::new(connection, generation, label, started);
                fresh.exchange(self);
            } else {
                prior = Some(self.place_snapshot());
                self.connection = connection;
                self.socket = label;
                self.hosts.generation = generation;
                self.tree_selection = Default::default();
                self.hosts.down = false;
                self.error = None;
                self.starting.clear();
                self.pending_group = None;
                self.ctx = None;
                self.confirm = None;
                self.renaming = None;
                self.files_reading.borrow_mut().clear();
                self.changes_asked.borrow_mut().clear();
            }
        } else {
            self.hosts.parked.insert(
                to.clone(),
                Box::new(views::View::new(connection, generation, label, started)),
            );
            self.hosts.visits.insert(0, to.clone());
            self.exchange(to.clone());
        }
        if to.is_none() && let Some(error) = self.hosts.restart.reconnect_error.take() {
            self.error = Some(error);
        }
        self.hosts.background = shown != to;
        self.apply(Update::Sessions(sessions), cx);
        self.apply(Update::Groups(groups), cx);
        self.restore_place(prior);
        let focus = self.connection.identity.as_ref().is_some_and(|id| {
            self.hosts.places.wanted.as_deref() == Some(id.as_str())
        });
        self.hosts.background = false;
        self.exchange(shown);
        if focus {
            self.hosts.places.wanted = None;
            self.focus_host(to.clone());
        }
        if to.is_some() && std::mem::take(&mut self.hosts.restore_remote_only) {
            self.host_disconnect(None, cx);
        } else {
            self.remember_hosts(cx);
        }
        if to.is_none() {
            self.auto_reload(cx);
        }
        cx.notify();
    }

    pub fn listen_host(
        generation: u64,
        updates: async_channel::Receiver<Update>,
        refresh: async_channel::Sender<Command>,
        cx: &mut Context<Self>,
    ) {
        use skiff_core::protocol::Event;

        const SLICE: Duration = Duration::from_millis(2);
        const SLICE_BYTES: usize = 64 * 1024;

        cx.spawn(async move |this, cx| {
            let mut next = updates.recv().await.ok();
            while let Some(first) = next.take() {
                let started = Instant::now();
                let alive = this.update(cx, |view, cx| {
                    view.with_host(generation, |v| {
                        let mut check_idle = false;
                        let mut redraw = false;
                        let mut remaining = SLICE_BYTES;
                        if v.hosts.down {
                            return false;
                        }
                        let queued = std::iter::from_fn(|| updates.try_recv().ok());
                        for (index, event) in std::iter::once(first).chain(queued).enumerate() {
                            let bytes = match &event {
                                Update::Event(
                                    Event::Output { data, .. } | Event::Snapshot { data, .. },
                                ) => data.len(),
                                _ => 0,
                            };
                            // Keep the FIFO head across the yield. An oversized
                            // update runs alone so parser and reply order stay intact.
                            if index > 0 && (bytes > remaining || started.elapsed() >= SLICE) {
                                next = Some(event);
                                break;
                            }
                            crate::perf::add(&crate::perf::UPDATES, 1);
                            if !redraw && v.drawn(&event) {
                                check_idle = true;
                                redraw = !v.hosts.background || !v.background_noop(&event);
                            }
                            if let Update::Groups(groups) = &event {
                                v.tree_selection.groups_changed(groups);
                            }
                            v.apply(event, cx);
                            remaining = remaining.saturating_sub(bytes);
                            if v.hosts.down || remaining == 0 {
                                break;
                            }
                        }
                        if check_idle {
                            let pending = v.hosts.restart.idle == Some(generation);
                            v.restart_if_idle(cx);
                            // Starting a restart changes the daemon panel.
                            redraw |= pending && v.hosts.restart.idle.is_none();
                        }
                        if redraw {
                            crate::perf::add(&crate::perf::REDRAWS, 1);
                            cx.notify();
                        }
                        !v.hosts.down
                    })
                });
                if !matches!(alive, Ok(Some(true))) {
                    break;
                }
                // A ready recv does not suspend. Requeue this Host behind
                // other foreground work before starting another ready slice.
                if next.is_some() || !updates.is_empty() {
                    tokio::task::yield_now().await;
                }
                if next.is_none() {
                    next = updates.recv().await.ok();
                }
            }
        })
        .detach();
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
    }

    pub fn host_lost(&mut self, cx: &mut Context<Self>) {
        if self.hosts.down {
            return;
        }
        self.hosts.down = true;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        for screen in &mut self.screens {
            screen.wait = None;
        }
        if self.hosts.restart.idle == Some(self.hosts.generation) {
            self.hosts.restart.idle = None;
        }
        self.connection.retire();
        self.starting.clear();
        self.find = None;
        self.pending_drop = None;
        self.skipper_wanted = None;
        self.admiral_wanted = false;
        self.pending_group = None;
        self.prompt = None;
        self.theme_pick = None;
        self.ctx = None;
        self.confirm = None;
        self.renaming = None;
        self.host_pick(self.hosts.shown.clone(), cx);
    }

    /// The person accepts the identity the Host answered with: it becomes the
    /// one this Host must report, and the Host is tried again.
    pub fn host_accept_identity(&mut self, token: &str, cx: &mut Context<Self>) {
        let Some((n, id)) = token.split_once('/') else {
            return;
        };
        let received = self
            .hosts
            .attempt_to(Some(id))
            .filter(|a| a.n.to_string() == n)
            .and_then(|a| Some((a.tried.clone()?, a.received.clone()?)));
        let Some((host, received)) = received else {
            self.hosts.error = Some(i18n::tr("gpui.noIdentity").into());
            return;
        };
        match store::accept_checked_identity(&self.hosts.file, &host, &received) {
            Ok(()) => {
                self.hosts_reload(cx);
                if let Some(a) = self.hosts.attempt_to(Some(id)) {
                    self.host_retry(a.n, cx);
                }
            }
            Err(e) => self.hosts.error = Some(e.to_string()),
        }
    }
}

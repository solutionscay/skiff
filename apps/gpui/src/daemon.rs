//! Tokio owns socket I/O. Only the GPUI thread touches the terminal grids.
pub(crate) mod reload;
use crate::i18n;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{Result, ensure};
use async_channel::{Receiver, Sender};
use skiff_client::{Client, host::local::SelectedHost};
use skiff_core::{
    group::{Group, Layout, SplitDir},
    project::{AgentInfo, Project},
    protocol::Event,
    session::{SessionInfo, SessionSpec},
};
use tokio::sync::broadcast::error::RecvError;

pub enum Command {
    Admiral(Arc<skiff_client::host::HostConnection>),
    Resize(String, u16, u16),
    /// Start a session. `split` puts it beside a pane and saves the group.
    Create(Box<SessionSpec>, Option<Placement>),
    Seen(String),
    /// Start a command for the peek of preview `u64`: no pane, no group.
    Peek(Box<SessionSpec>, u64),
    /// End sessions: stop each process and drop it from the list.
    Kill(Vec<String>),
    End(crate::side::skippers::ClosePins, Vec<String>),
    Selection(Box<crate::tree_selection::Change>),
    /// Give a session a name. An empty name clears it.
    Rename(String, String),
    /// Save a group whose layout this client changed.
    SaveGroup(Group),
    DeleteGroup(String),
    /// Add the folder as a project in this daemon's `projects.toml`. A
    /// project from the person's list keeps its name, letters, color, fleet
    /// and theme.
    AddProject(PathBuf, Option<Box<Project>>),
    Projects,
    /// Edit the agents, then read the list again. `None`: only read it.
    Agents(Option<AgentEdit>),
}

/// An edit of the agents in `projects.toml`, as Settings › Agents makes it.
pub enum AgentEdit {
    /// The agents that are on, by id.
    Enabled(Vec<String>),
    /// An agent's command line. An unknown id adds the agent.
    Program(String, String),
    Remove(Box<AgentInfo>),
    /// Give an agent a new name. It keeps its command and its switch.
    Rename(String, String),
    Restore,
}

pub struct Split {
    pub session: String,
    pub dir: SplitDir,
    pub group: Option<String>,
}

/// Where a new session goes in a group: beside a pane, or into an empty pane.
pub enum Placement {
    Split(Split),
    Slot { group: String, slot: String },
}

pub enum Update {
    ResizeFailed(String, crate::GridSize),
    Admiral(
        Arc<skiff_client::host::HostConnection>,
        Result<String, String>,
    ),
    Data(Option<Arc<skiff_client::host::HostConnection>>),
    Open(Box<SessionInfo>, Option<Group>),
    Event(Event),
    Groups(Vec<Group>),
    SelectionFocus(Option<String>, String, Option<String>),
    DropFocus(Option<String>, String, Option<String>),
    /// This daemon's projects, then the person's own not added yet.
    /// The open projects, the person's own to add, and the closed ones.
    Projects(Vec<Project>, Vec<Project>, Vec<Project>),
    Agents(Vec<AgentInfo>),
    /// The Skiff agent's name and the word for a Skipper, from `projects.toml`.
    /// Then the agent that Settings names for the Skiff agent.
    Names(String, String, Option<String>, Vec<String>, bool),
    /// The event stream lagged: the whole list again.
    Sessions(Vec<SessionInfo>),
    Added(PathBuf),
    /// skiffd started the peek command of a preview, or refused.
    Peeked(u64, Result<SessionInfo, String>),
    /// Each Skipper's face from its own folder, by scope: the seed and the picked color.
    Avatars(std::collections::HashMap<String, (u32, Option<String>)>),
    Error(String),
    /// The link to a Host ended. Nothing more comes from this connection.
    Lost,
}

/// Whose daemon a connection serves, and so whose files its commands may read.
#[derive(Clone)]
pub enum Scope {
    /// This computer's skiffd. `live`: the running Skiff's.
    Local { inventory: PathBuf, live: bool },
    /// A remote Host's skiffd, by its shown name. Its projects, its agent
    /// settings and its files are on that Host: no command reads or writes
    /// this computer's files for it.
    Remote {
        name: String,
        selection: skiff_client::host::local::HostSelection,
        identity: skiff_host_api::HostId,
    },
}

/// The tasks of one connection. They end with it, so nothing of a Host the
/// window left reads its socket or sends an update.
#[derive(Clone, Default)]
struct Tasks(Arc<Mutex<Vec<tokio::task::AbortHandle>>>);

impl Tasks {
    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let handle = tokio::spawn(work).abort_handle();
        let mut list = self.0.lock().unwrap();
        list.retain(|h| !h.is_finished());
        list.push(handle);
    }

    fn end(&self) {
        for handle in self.0.lock().unwrap().drain(..) {
            handle.abort();
        }
    }
}

pub struct Connection {
    pub local_host: Option<Arc<crate::local_host::LocalHost>>,
    pub identity: Option<skiff_host_api::HostId>,
    pub data: Option<Arc<skiff_client::host::HostConnection>>,
    pub picker_fault: Option<String>,
    pub projects_loaded: bool,
    pub admiral_folder: bool,
    pub client: Arc<Client>,
    pub(crate) update_offer: reload::Offer,
    pub(crate) restart_peer: Option<crate::launch::RestartPeer>,
    pub commands: Sender<Command>,
    pub sessions: Vec<SessionInfo>,
    pub groups: Vec<Group>,
    /// The daemon's version, for the status bar.
    pub version: String,
    pub protocol: u32,
    pub hung: bool,
    tasks: Tasks,
    /// A remote Host's selection: it holds the SSH forward open.
    link: Option<Arc<SelectedHost>>,
}

impl Connection {
    /// Never infer a local clipboard route from missing remote metadata.
    pub fn matches_clipboard_route(&self, remote: bool) -> bool {
        if self.client.is_closed() {
            return false;
        }
        match (&self.link, remote) {
            (None, false) => true,
            (Some(link), true) => {
                self.identity.as_ref() == Some(&link.connection().hello().host.host_id)
                    && Arc::ptr_eq(&link.client(), &self.client)
            }
            _ => false,
        }
    }

    pub fn selection_allowed(&self, remote: bool, capability: skiff_host_api::Capability) -> bool {
        self.matches_clipboard_route(remote)
            && self
                .link
                .as_ref()
                .is_none_or(|link| link.connection().hello().require(&capability).is_ok())
    }

    pub fn same_data(&self, source: &Option<Arc<skiff_client::host::HostConnection>>) -> bool {
        match (&self.data, source) {
            (Some(now), Some(old)) => Arc::ptr_eq(now, old) && !now.is_closed(),
            (None, None) => true,
            _ => false,
        }
    }

    pub fn retire(&mut self) {
        self.tasks.end();
        self.local_host = None;
        self.link = None;
        self.data = None;
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.tasks.end();
    }
}

/// Serialize session metadata from commands and events. Output forwarding
/// never takes this lock, even when the window queue is full.
#[derive(Clone, Default)]
struct Followed {
    metadata: Arc<tokio::sync::Mutex<()>>,
    streams: Arc<Mutex<Streams>>,
    tasks: Tasks,
}

#[derive(Default)]
struct Streams {
    by_id: HashMap<String, tokio::task::JoinHandle<()>>,
}

impl Drop for Streams {
    fn drop(&mut self) {
        for task in self.by_id.values() {
            task.abort();
        }
    }
}

impl Followed {
    async fn retire(&self, id: &str) {
        let task = self.streams.lock().unwrap().by_id.remove(id);
        if let Some(task) = task {
            // Abort alone can race a final send. Finish before publishing
            // removal or allowing a new subscription for this ID.
            task.abort();
            let _ = task.await;
        }
    }
}

/// `live`: the daemon is the running Skiff's.
pub async fn connect(
    socket: PathBuf,
    inventory: PathBuf,
    live: bool,
    owner: String,
) -> Result<(Connection, Receiver<Update>)> {
    let client = Arc::new(Client::connect(&socket).await?);
    let (mut connection, updates) =
        serve(client, Scope::Local { inventory, live }, owner, None).await?;
    if let Some(id) = connection.identity.clone() {
        let local = Arc::new(crate::local_host::LocalHost::new(
            socket,
            id,
            connection.client.clone(),
        ));
        connection.local_host = Some(local.clone());
        connection.tasks.spawn(async move { local.watch().await });
    }
    Ok((connection, updates))
}

/// The connection on a client that reached its skiffd. `link`: what holds a
/// remote Host's forward open, for as long as the connection lives.
pub async fn serve(
    client: Arc<Client>,
    scope: Scope,
    owner: String,
    remote: Option<(Arc<SelectedHost>, skiff_client::DaemonInfo)>,
) -> Result<(Connection, Receiver<Update>)> {
    // A local socket can accept a connection without answering even Ping.
    // Keep its client for a requested restart, with no subscriptions or input.
    // The remote Ping is the one activation checked against the Host pin.
    let (link, info) = if let Some((link, info)) = remote {
        (Some(link), info)
    } else {
        match tokio::time::timeout(std::time::Duration::from_secs(2), client.daemon_info()).await {
            Ok(info) => (None, info?),
            Err(_) => {
                let (tx, updates) = async_channel::bounded(1);
                let (commands, _) = async_channel::unbounded();
                let tasks = Tasks::default();
                tasks.spawn(watch_link(client.clone(), tx));
                return Ok((Connection {
                    local_host: None,
                    identity: None,
                    data: None,
                    picker_fault: None,
                    projects_loaded: false,
                    admiral_folder: false,
                    client,
                    commands,
                    sessions: Vec::new(),
                    groups: Vec::new(),
                    version: String::new(),
                    protocol: 0,
                    hung: true,
                    update_offer: reload::Offer::Restart,
                    restart_peer: None,
                    tasks,
                    link: None,
                }, updates));
            }
        }
    };
    // The connection names this client: its peek tools stay its own, and no
    // other app ends them as strays.
    let named = skiff_core::protocol::Request::PeekOwner { owner };
    if let Err(e) = client.request(named).await {
        eprintln!("peek owner: {e:#}");
    }
    let events = client.events();
    let sessions = client.list_sessions().await?;
    let groups = client.list_groups().await?;
    let (restart_peer, update_offer) = if link.is_none() {
        (crate::launch::RestartPeer::local(&client, &info), reload::check(&info).await)
    } else {
        (None, reload::Offer::None)
    };
    let version = info.version;
    let identity = info
        .identity
        .and_then(|i| skiff_host_api::HostId::try_from(i.host_id).ok());
    let (tx, updates) = async_channel::bounded(1024);
    let (commands, rx) = async_channel::unbounded();
    let followed = Followed::default();
    let tasks = followed.tasks.clone();
    for session in &sessions {
        followed.start(&client, session.id.clone(), &tx);
    }
    tasks.spawn(listen(client.clone(), events, followed.clone(), tx.clone()));
    tasks.spawn(run(client.clone(), rx, tx.clone(), followed, scope.clone()));
    tasks.spawn(watch_link(client.clone(), tx.clone()));
    tasks.spawn(catalog(client.clone(), tx.clone(), scope));
    Ok((
        Connection {
            local_host: None,
            identity,
            data: None,
            picker_fault: None,
            projects_loaded: false,
            admiral_folder: false,
            client,
            commands,
            sessions,
            groups,
            version,
            protocol: info.protocol,
            hung: false,
            update_offer,
            restart_peer,
            tasks,
            link,
        },
        updates,
    ))
}

/// Tells the window when a Host's link ends: ssh stopped, the network
/// went, or skiffd there closed the connection.
async fn watch_link(client: Arc<Client>, tx: Sender<Update>) {
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if client.is_closed() {
            let _ = tx.send(Update::Lost).await;
            return;
        }
    }
}

/// The agent list and the projects: both read config and run git, so they
/// load after the window opens.
async fn catalog(client: Arc<Client>, tx: Sender<Update>, scope: Scope) {
    match client.list_agents().await {
        Ok(a) => {
            let _ = tx.send(Update::Agents(a)).await;
        }
        Err(e) => {
            let _ = tx.send(Update::Error(format!("{}: {e}", i18n::tr("settings.tab.agents")))).await;
        }
    }
    match scope {
        Scope::Remote {
            selection,
            identity,
            ..
        } => remote_catalog(selection, identity, tx).await,
        local => projects(&tx, &local).await,
    }
}

/// The data forward lives independently of terminal input. Subscribe before
/// fetching the first snapshot so an intervening project edit is observed.
async fn remote_catalog(
    selection: skiff_client::host::local::HostSelection,
    identity: skiff_host_api::HostId,
    tx: Sender<Update>,
) {
    use skiff_client::host::data;
    use std::time::Duration;
    while !tx.is_closed() {
        let Ok(plane) = selection.connect_data(&identity).await else {
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        };
        let c = plane.connection();
        let mut events = plane.events().ok();
        if tx.send(Update::Data(Some(c.clone()))).await.is_err() {
            return;
        }
        while !c.is_closed() {
            if let Ok(rows) = data::project_list(&c).await {
                // Both project models share the serialized contract. A remote
                // background path must never reach the local image loader.
                let projects = rows
                    .into_iter()
                    .map(|mut p| {
                        p.background = None;
                        serde_json::from_value::<Project>(serde_json::to_value(p)?)
                    })
                    .collect::<Result<Vec<_>, serde_json::Error>>();
                match projects {
                    Ok(rows) => {
                        let (closed, open) = rows.into_iter().partition(|p| p.closed);
                        if tx
                            .send(Update::Projects(open, Vec::new(), closed))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Update::Error(format!("{}: {e}", i18n::tr("section.projects")))).await;
                    }
                }
            }
            if let Ok(s) = data::skipper_settings(&c).await {
                let _ = tx
                    .send(Update::Names(
                        s.name.unwrap_or_else(|| "Admiral".into()),
                        s.skipper_name.unwrap_or_else(|| "Skipper".into()),
                        s.agent,
                        s.skippers_order,
                        s.folder.is_some(),
                    ))
                    .await;
            }
            if c.is_closed() {
                break;
            }
            let wait = Duration::from_secs(10);
            match &mut events {
                Some(events) => {
                    if let Ok(Err(_)) = tokio::time::timeout(wait, events.recv()).await {
                        break;
                    }
                }
                None => tokio::time::sleep(wait).await,
            }
        }
        let _ = tx.send(Update::Data(None)).await;
    }
}

/// Reads `projects.toml` and runs git with optional locks off: no file changes.
async fn projects(tx: &Sender<Update>, scope: &Scope) {
    let (inventory, live) = match scope {
        Scope::Local { inventory, live } => (inventory.clone(), *live),
        Scope::Remote { .. } => return,
    };
    let names = tokio::task::spawn_blocking(|| {
        let cfg = skiff_core::config::load().unwrap_or_default();
        (
            skiff_client::skipper::name(&cfg),
            cfg.skiff_agent.skipper_word(),
            cfg.skiff_agent.agent,
            cfg.skiff_agent.skippers_order,
        )
    })
    .await;
    if let Ok(Ok(faces)) = tokio::task::spawn_blocking(avatars).await {
        let _ = tx.send(Update::Avatars(faces)).await;
    }
    if let Ok((main, word, agent, order)) = names {
        let _ = tx.send(Update::Names(main, word, agent, order, true)).await;
    }
    let read = tokio::task::spawn_blocking(
        move || -> Result<(Vec<Project>, Vec<Project>, Vec<Project>)> {
            let mine = skiff_core::project::list()?;
            if live {
                let (closed, open) = mine.into_iter().partition(|p| p.closed);
                return Ok((open, Vec::new(), closed));
            }
            // The person's projects, read only. In test mode this is the temporary HOME's.
            let theirs = skiff_core::config::load_from(&inventory)
                .map(|c| c.projects)
                .unwrap_or_default()
                .into_iter()
                .filter(|p| !p.closed && p.path.is_dir())
                .filter(|p| {
                    !mine
                        .iter()
                        .any(|m| skiff_core::project::same_path(&m.path, &p.path))
                })
                .map(|p| Project::from_config(&p))
                .collect();
            let (closed, open) = mine.into_iter().partition(|p| p.closed);
            Ok((open, theirs, closed))
        },
    )
    .await;
    let update = match read {
        Ok(Ok((mine, theirs, closed))) => Update::Projects(mine, theirs, closed),
        Ok(Err(e)) => Update::Error(format!("{}: {e}", i18n::tr("section.projects"))),
        Err(e) => Update::Error(e.to_string()),
    };
    let _ = tx.send(update).await;
}

/// `skipper_avatars` of the desktop app, read only: `avatar = "gen:N"` and
/// `color` in the Skiff agent's folder, `fleets/<fleet>/` and
/// `projects/<project>/`. A folder with no file gives no entry.
fn avatars() -> Result<std::collections::HashMap<String, (u32, Option<String>)>> {
    use skiff_client::skipper;
    let cfg = skiff_core::config::load()?;
    let mut scopes = vec![String::new()];
    for p in &cfg.projects {
        scopes.push(p.name.clone());
        if let Some(f) = &p.fleet {
            scopes.push(format!("fleet:{f}"));
        }
    }
    let mut out = std::collections::HashMap::new();
    for scope in scopes {
        let dir = match (scope.as_str(), scope.strip_prefix("fleet:")) {
            ("", _) => skipper::folder(&cfg),
            (_, Some(fleet)) => skipper::fleet_folder(&cfg, fleet),
            (project, None) => skipper::project_folder(&cfg, project),
        };
        let Some(text) = dir
            .ok()
            .and_then(|d| std::fs::read_to_string(d.join(skipper::AVATAR_FILE)).ok())
        else {
            continue;
        };
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
            continue;
        };
        let seed = doc
            .get("avatar")
            .and_then(|v| v.as_str())
            .and_then(|v| v.strip_prefix("gen:"))
            .and_then(|v| v.parse().ok());
        let color = doc.get("color").and_then(|v| v.as_str()).map(str::to_owned);
        if let Some(seed) = seed {
            out.insert(scope, (seed, color));
        }
    }
    Ok(out)
}

/// Every event besides output: state, title, exit, program changes, new and
/// removed sessions, and group changes. The daemon derives them from the PTY
/// and the foreground process for any program, an agent typed in a shell too.
async fn listen(
    client: Arc<Client>,
    mut events: tokio::sync::broadcast::Receiver<Event>,
    followed: Followed,
    tx: Sender<Update>,
) {
    loop {
        let event = match events.recv().await {
            Ok(e) => e,
            Err(RecvError::Lagged(_)) => {
                // Keep an Open or Peeked update from passing the list read
                // and then getting removed by an older snapshot.
                let metadata = followed.metadata.lock().await;
                if let Ok(list) = client.list_sessions().await {
                    let ids: HashSet<_> = list.iter().map(|s| s.id.clone()).collect();
                    let gone: Vec<_> = followed
                        .streams
                        .lock()
                        .unwrap()
                        .by_id
                        .keys()
                        .filter(|id| !ids.contains(*id))
                        .cloned()
                        .collect();
                    for id in gone {
                        followed.retire(&id).await;
                    }
                    if tx.send(Update::Sessions(list)).await.is_err() {
                        return;
                    }
                    for id in ids {
                        followed.start(&client, id, &tx);
                    }
                }
                drop(metadata);
                if let Ok(g) = client.list_groups().await {
                    let _ = tx.send(Update::Groups(g)).await;
                }
                continue;
            }
            Err(RecvError::Closed) => {
                let _ = tx
                    .send(Update::Error(i18n::tr("gpui.daemonClosed").into()))
                    .await;
                return;
            }
        };
        match &event {
            Event::SessionCreated { session } => {
                let id = session.id.clone();
                if followed
                    .publish(&client, &tx, id, Update::Event(event))
                    .await
                    .is_err()
                {
                    return;
                }
                continue;
            }
            Event::SessionRemoved { session } => {
                let _metadata = followed.metadata.lock().await;
                followed.retire(session).await;
                if tx.send(Update::Event(event)).await.is_err() {
                    return;
                }
                continue;
            }
            Event::GroupsChanged {} => {
                if let Ok(g) = client.list_groups().await {
                    let _ = tx.send(Update::Groups(g)).await;
                }
                continue;
            }
            _ => {}
        }
        if tx.send(Update::Event(event)).await.is_err() {
            return;
        }
    }
}

async fn run(
    client: Arc<Client>,
    rx: Receiver<Command>,
    tx: Sender<Update>,
    followed: Followed,
    scope: Scope,
) {
    while let Ok(cmd) = rx.recv().await {
        // A command that reads or writes this computer's files is not for a
        // remote Host: it is refused, and nothing runs here in its place.
        if let Scope::Remote { name, .. } = &scope
            && let Some(what) = local_only(&cmd)
        {
            if let Command::Peek(_, preview) = cmd {
                let why = i18n::unavailable(what, &name);
                let _ = tx.send(Update::Peeked(preview, Err(why))).await;
            } else {
                let _ = tx
                    .send(Update::Error(i18n::unavailable(what, &name)))
                    .await;
            }
            continue;
        }
        let result = match cmd {
            Command::Admiral(c) => {
                use skiff_client::host::data;
                let tx = tx.clone();
                followed.tasks.spawn(async move {
                    let result = data::skipper_open(&c, None)
                        .await
                        .map_err(data::message)
                        .and_then(|opened| {
                            opened
                                .map(|o| skiff_client::host::restore_session(o.session).id)
                                .ok_or_else(|| i18n::tr("gpui.startAgent").to_owned())
                        });
                    let _ = tx.send(Update::Admiral(c, result)).await;
                });
                Ok(())
            }
            Command::Resize(id, cols, rows) => {
                let result = client.resize(&id, cols, rows).await;
                if result.is_err() {
                    let _ = tx
                        .send(Update::ResizeFailed(id, crate::GridSize(cols, rows)))
                        .await;
                }
                result
            }
            Command::Create(spec, split) => open(&client, &tx, &followed, *spec, split).await,
            Command::Seen(id) => client.seen(&id).await,
            Command::Peek(spec, preview) => {
                match client.create_session(*spec).await {
                    Ok(info) => {
                        let id = info.id.clone();
                        followed
                            .publish(&client, &tx, id, Update::Peeked(preview, Ok(info)))
                            .await
                    }
                    Err(e) => {
                        let _ = tx.send(Update::Peeked(preview, Err(e.to_string()))).await;
                        Ok(())
                    }
                }
            }
            Command::Selection(change) => change.apply(&client, &tx).await,
            Command::Kill(ids) => end_sessions(&client, ids, Default::default()).await,
            Command::End(pins, ids) => end_sessions(&client, ids, pins).await,
            Command::Rename(id, name) => client.rename_session(&id, &name).await.map(|_| ()),
            Command::SaveGroup(group) => client.save_group(group).await.map(|_| ()),
            Command::DeleteGroup(id) => client.delete_group(&id).await,
            Command::AddProject(path, from) => {
                let dir = path.clone();
                match tokio::task::spawn_blocking(move || {
                    let Some(p) = from else {
                        return skiff_core::config::add_project(
                            &dir,
                            None,
                            None,
                            None,
                            None,
                            Vec::new(),
                            None,
                        );
                    };
                    let added = skiff_core::config::add_project(
                        &dir,
                        Some(p.name.clone()),
                        Some(p.short.clone()),
                        p.color.clone(),
                        None,
                        Vec::new(),
                        p.fleet.clone(),
                    )?;
                    if p.theme.is_some() {
                        skiff_core::config::set_project_theme(&added.name, p.theme.as_deref())?;
                    }
                    Ok(added)
                })
                .await
                {
                    Ok(Ok(p)) => {
                        projects(&tx, &scope).await;
                        let _ = tx.send(Update::Added(p.path)).await;
                        Ok(())
                    }
                    Ok(Err(e)) => Err(e),
                    Err(e) => Err(e.into()),
                }
            }
            Command::Projects => {
                projects(&tx, &scope).await;
                Ok(())
            }
            Command::Agents(edit) => {
                let edited = match edit {
                    None => Ok(Ok(())),
                    Some(edit) => {
                        tokio::task::spawn_blocking(move || {
                            use skiff_core::config;
                            match edit {
                                AgentEdit::Enabled(on) => config::set_enabled_agents(&on),
                                AgentEdit::Program(id, line) => {
                                    config::set_agent_command(&id, &line)
                                }
                                AgentEdit::Remove(row) => config::remove_agent_checked(&row),
                                AgentEdit::Rename(id, name) => config::rename_agent(&id, &name),
                                AgentEdit::Restore => config::restore_agents(),
                            }
                        })
                        .await
                    }
                };
                if let Ok(list) = client.list_agents().await {
                    let _ = tx.send(Update::Agents(list)).await;
                }
                match edited {
                    Ok(result) => result,
                    Err(e) => Err(e.into()),
                }
            }
        };
        if let Err(e) = result {
            let _ = tx.send(Update::Error(e.to_string())).await;
        }
    }
}

/// Finish the confirmed list before changing project or fleet membership.
pub(crate) async fn end_sessions(client: &Client, ids: Vec<String>, pins: crate::side::skippers::ClosePins) -> Result<()> {
    let mut result = Ok(());
    for id in ids {
        // A session that ended by itself is gone already: no error.
        match client.kill(&id).await {
            Ok(()) => pins.closed(&id),
            Err(e) if e.to_string().contains("no such session") => {}
            Err(e) => result = Err(e),
        }
    }
    result
}

/// What a command needs of this computer's files, if anything: a remote Host
/// has its own, and this client cannot reach them.
fn local_only(cmd: &Command) -> Option<&'static str> {
    match cmd {
        Command::AddProject(..) => Some(i18n::tr("section.projects")),
        Command::Agents(Some(_)) => Some(i18n::tr("settings.tab.agents")),
        // A preview runs a tool on a file of this computer.
        Command::Peek(..) => Some(i18n::tr("gpui.previews")),
        _ => None,
    }
}

// Change only the focused leaf. Preserve the other panes and their ratios.
fn split_leaf(layout: &mut Layout, split: &Split, id: &str) -> bool {
    match layout {
        Layout::Pane { session } if session == &split.session => {
            *layout = Layout::Split {
                dir: split.dir,
                ratio: 0.5,
                a: Box::new(layout.clone()),
                b: Box::new(Layout::Pane {
                    session: id.to_owned(),
                }),
            };
            true
        }
        Layout::Pane { .. } => false,
        Layout::Split { a, b, .. } => split_leaf(a, split, id) || split_leaf(b, split, id),
    }
}

fn fill_leaf(layout: &mut Layout, slot: &str, id: &str) -> bool {
    match layout {
        Layout::Pane { session } if session == slot => {
            *session = id.to_owned();
            true
        }
        Layout::Pane { .. } => false,
        Layout::Split { a, b, .. } => fill_leaf(a, slot, id) || fill_leaf(b, slot, id),
    }
}

async fn open(
    client: &Arc<Client>,
    tx: &Sender<Update>,
    followed: &Followed,
    spec: SessionSpec,
    placement: Option<Placement>,
) -> Result<()> {
    let mut target = None;
    let mut into_slot = None;
    let split = match placement {
        Some(Placement::Split(split)) => Some(split),
        Some(Placement::Slot { group, slot }) => {
            into_slot = Some((group, slot));
            None
        }
        None => None,
    };
    if let Some(split) = split {
        let groups = client.list_groups().await?;
        let group = if let Some(id) = &split.group {
            groups
                .into_iter()
                .find(|g| g.id == *id)
                .ok_or_else(|| anyhow::anyhow!(i18n::tr("gpui.groupClosed")))?
        } else {
            Group {
                id: String::new(),
                name: format!("Split {}", groups.len() + 1),
                focus: None,
                cwd: spec.cwd.as_ref().map(|c| c.display().to_string()),
                layout: Layout::Pane {
                    session: split.session.clone(),
                },
            }
        };
        ensure!(
            group.layout.sessions().contains(&split.session),
            i18n::tr("gpui.paneClosed")
        );
        ensure!(group.layout.sessions().len() < 4, i18n::tr("view.full"));
        target = Some((group, split));
    }
    if let Some((gid, slot)) = &into_slot {
        ensure!(
            client
                .list_groups()
                .await?
                .iter()
                .any(|g| g.id == *gid && g.layout.sessions().contains(slot)),
            i18n::tr("gpui.emptyPaneClosed")
        );
    }
    // The configured command line runs as it is: no flag is added to it.
    let info = client.create_session(spec).await?;
    let id = info.id.clone();
    let mut saved = None;
    if let Some((mut group, split)) = target {
        split_leaf(&mut group.layout, &split, &id);
        group.focus = Some(id.clone());
        match client.save_group(group).await {
            Ok(group) => saved = Some(group),
            Err(e) => tx.send(Update::Error(e.to_string())).await?,
        }
    }
    // An empty pane takes the session: its leaf gets the session's id.
    if let Some((gid, slot)) = into_slot {
        if let Some(mut group) = client
            .list_groups()
            .await?
            .into_iter()
            .find(|g| g.id == gid)
            && fill_leaf(&mut group.layout, &slot, &id)
        {
            group.focus = Some(id.clone());
            match client.save_group(group).await {
                Ok(group) => saved = Some(group),
                Err(e) => tx.send(Update::Error(e.to_string())).await?,
            }
        } else {
            tx.send(Update::Error(
                i18n::tr("gpui.paneSeparate").into(),
            ))
            .await?;
        }
    }
    followed
        .publish(client, tx, id, Update::Open(Box::new(info), saved))
        .await
}

impl Followed {
    async fn publish(
        &self,
        client: &Arc<Client>,
        tx: &Sender<Update>,
        id: String,
        update: Update,
    ) -> Result<()> {
        let _metadata = self.metadata.lock().await;
        tx.send(update).await?;
        self.start(client, id, tx);
        Ok(())
    }

    fn start(&self, client: &Arc<Client>, id: String, tx: &Sender<Update>) {
        let mut streams = self.streams.lock().unwrap();
        let std::collections::hash_map::Entry::Vacant(slot) = streams.by_id.entry(id.clone()) else {
            return;
        };
        let mut stream = SessionStream {
            output: client.output(&id),
            client: client.clone(),
            id: id.clone(),
        };
        let owner = Arc::downgrade(&self.streams);
        let tasks = self.tasks.clone();
        let tx = tx.clone();
        let task = tokio::spawn(async move {
            let result = stream.forward(&tx).await;
            let Some(owner) = owner.upgrade() else { return };
            let mut streams = owner.lock().unwrap();
            if streams
                .by_id
                .get(&id)
                .is_none_or(|task| task.id() != tokio::task::id())
            {
                return;
            }
            streams.by_id.remove(&id);
            drop(stream);
            drop(streams);
            // A full window queue must not prevent a retry. A session that
            // ended before the subscribe is no error.
            if let Err(e) = result
                && !e.to_string().contains("no such session")
            {
                tasks.spawn(async move {
                    let _ = tx.send(Update::Error(e.to_string())).await;
                });
            }
        });
        slot.insert(task);
    }
}

struct SessionStream {
    client: Arc<Client>,
    id: String,
    output: skiff_client::Output,
}

impl Drop for SessionStream {
    fn drop(&mut self) {
        self.client.retire_output(&self.id, &self.output);
    }
}

impl SessionStream {
    async fn forward(&mut self, tx: &Sender<Update>) -> Result<()> {
        loop {
            self.client.subscribe(&self.id).await?;
            loop {
                match self.output.recv().await {
                    Ok(event) => {
                        if tx.send(Update::Event(event)).await.is_err() {
                            return Ok(());
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        self.output.clear();
                        break;
                    }
                    Err(RecvError::Closed) => return Ok(()),
                }
            }
        }
    }
}

pub fn shell_spec(cwd: Option<PathBuf>, cols: u16, rows: u16) -> SessionSpec {
    SessionSpec {
        cwd,
        cols,
        rows,
        ..Default::default()
    }
}

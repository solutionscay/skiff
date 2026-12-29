//! Tokio owns socket I/O. Only the GPUI thread touches the terminal grids.
use std::{
    collections::HashSet,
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
    session::{SessionInfo, SessionSpec, SessionState},
};
use tokio::sync::broadcast::error::RecvError;

pub enum Command {
    /// Explicit menu requests only. Ordinary commands keep the live guard.
    Tree(Box<Command>),
    Resize(String, u16, u16),
    /// Start a session. `split` puts it beside a pane and saves the group.
    Create(Box<SessionSpec>, Option<Placement>),
    Seen(String),
    /// Start a command for the peek of preview `u64`: no pane, no group.
    Peek(Box<SessionSpec>, u64),
    /// End sessions: stop each process and drop it from the list.
    Kill(Vec<String>),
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
    Remove(String),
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
    Open(Box<SessionInfo>, Option<Group>),
    Event(Event),
    Groups(Vec<Group>),
    /// This daemon's projects, then the person's own not added yet.
    /// The open projects, the person's own to add, and the closed ones.
    Projects(Vec<Project>, Vec<Project>, Vec<Project>),
    Agents(Vec<AgentInfo>),
    /// The Skiff agent's name and the word for a Skipper, from `projects.toml`.
    /// Then the agent that Settings names for the Skiff agent.
    Names(String, String, Option<String>),
    /// The event stream lagged: the whole list again.
    Sessions(Vec<SessionInfo>),
    Added(PathBuf),
    /// skiffd started the peek command of a preview, or refused.
    Peeked(u64, Result<SessionInfo, String>),
    /// Each Skipper's face from its own folder, by scope: the seed and the picked color.
    Avatars(std::collections::HashMap<String, (u32, Option<String>)>),
    Error(String),
    /// The link to a remote Host ended. Nothing more comes from this connection.
    Lost,
}

/// Whose daemon a connection serves, and so whose files its commands may read.
#[derive(Clone)]
pub enum Scope {
    /// This computer's skiffd. `live`: the running Skiff's, read only by default.
    Local { inventory: PathBuf, live: bool },
    /// A remote Host's skiffd, by its shown name. Its projects, its agent
    /// settings and its files are on that Host: no command reads or writes
    /// this computer's files for it.
    Remote { name: String },
}

impl Scope {
    fn live(&self) -> bool {
        matches!(self, Scope::Local { live: true, .. })
    }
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
    pub client: Arc<Client>,
    pub commands: Sender<Command>,
    pub sessions: Vec<SessionInfo>,
    pub groups: Vec<Group>,
    /// The daemon's version, for the status bar.
    pub version: String,
    tasks: Tasks,
    /// A remote Host's selection: it holds the SSH forward open.
    _link: Option<Arc<SelectedHost>>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.tasks.end();
    }
}

/// The sessions whose output this client follows, so a session it starts
/// and the event that announces it share one stream.
type Followed = (Arc<Mutex<HashSet<String>>>, Tasks);

/// `live`: the daemon is the running Skiff's. Tree writes require explicit consent.
pub async fn connect(
    socket: PathBuf,
    inventory: PathBuf,
    live: bool,
    owner: String,
) -> Result<(Connection, Receiver<Update>)> {
    let client = Arc::new(Client::connect(&socket).await?);
    serve(client, Scope::Local { inventory, live }, owner, None).await
}

/// The connection on a client that reached its skiffd. `link`: what holds a
/// remote Host's forward open, for as long as the connection lives.
pub async fn serve(
    client: Arc<Client>,
    scope: Scope,
    owner: String,
    link: Option<Arc<SelectedHost>>,
) -> Result<(Connection, Receiver<Update>)> {
    // The connection names this client: its peek tools stay its own, and no
    // other app ends them as strays. Live mode starts none.
    if !scope.live() {
        let named = skiff_core::protocol::Request::PeekOwner { owner };
        if let Err(e) = client.request(named).await {
            eprintln!("peek owner: {e:#}");
        }
    }
    let mut sessions = client.list_sessions().await?;
    sessions.retain(|s| s.state != SessionState::Done);
    let groups = client.list_groups().await?;
    let version = client.hello().await.map(|h| h.0).unwrap_or_default();
    let (tx, updates) = async_channel::bounded(1024);
    let (commands, rx) = async_channel::unbounded();
    let followed: Followed = (Default::default(), Tasks::default());
    let tasks = followed.1.clone();
    for session in &sessions {
        follow(&client, &followed, session.id.clone(), &tx);
    }
    // Subscribe before anything else can start a session.
    let events = client.events();
    tasks.spawn(listen(client.clone(), events, followed.clone(), tx.clone()));
    tasks.spawn(run(client.clone(), rx, tx.clone(), followed, scope.clone()));
    if matches!(scope, Scope::Remote { .. }) {
        tasks.spawn(watch_link(client.clone(), tx.clone()));
    }
    tasks.spawn(catalog(client.clone(), tx.clone(), scope));
    Ok((
        Connection {
            client,
            commands,
            sessions,
            groups,
            version,
            tasks,
            _link: link,
        },
        updates,
    ))
}

/// Tells the window when a remote Host's link ends: ssh stopped, the network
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
/// load after the window opens. Read-only live mode needs no
/// agent list.
async fn catalog(client: Arc<Client>, tx: Sender<Update>, scope: Scope) {
    if scope.live() && !crate::launch::tree_writes() {
        return projects(&tx, &scope).await;
    }
    match client.list_agents().await {
        Ok(a) => {
            let _ = tx.send(Update::Agents(a)).await;
        }
        Err(e) => {
            let _ = tx.send(Update::Error(format!("Agents: {e}"))).await;
        }
    }
    projects(&tx, &scope).await;
}

/// Reads `projects.toml` and runs git with optional locks off: no file changes.
async fn projects(tx: &Sender<Update>, scope: &Scope) {
    let (inventory, live) = match scope {
        Scope::Local { inventory, live } => (inventory.clone(), *live),
        // A remote Host's projects are in its own files. This client reads
        // none of them, and it shows none of this computer's in their place.
        Scope::Remote { .. } => {
            let _ = tx.send(Update::Avatars(Default::default())).await;
            let _ = tx
                .send(Update::Projects(Vec::new(), Vec::new(), Vec::new()))
                .await;
            return;
        }
    };
    let names = tokio::task::spawn_blocking(|| {
        let cfg = skiff_core::config::load().unwrap_or_default();
        (
            skiff_client::skipper::name(&cfg),
            cfg.skiff_agent.skipper_word(),
            cfg.skiff_agent.agent.clone(),
        )
    })
    .await;
    if let Ok(Ok(faces)) = tokio::task::spawn_blocking(avatars).await {
        let _ = tx.send(Update::Avatars(faces)).await;
    }
    if let Ok((main, word, agent)) = names {
        let _ = tx.send(Update::Names(main, word, agent)).await;
    }
    let read = tokio::task::spawn_blocking(
        move || -> Result<(Vec<Project>, Vec<Project>, Vec<Project>)> {
            let mine = skiff_core::project::list()?;
            if live {
                // Every project is the daemon's own: nothing to add.
                let (mut closed, open): (Vec<_>, Vec<_>) = mine.into_iter().partition(|p| p.closed);
                if !crate::launch::tree_writes() {
                    closed.clear();
                }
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
        Ok(Err(e)) => Update::Error(format!("Projects: {e}")),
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
                // Missed events: read the lists again. Output streams are separate.
                if let Ok(list) = client.list_sessions().await {
                    for s in &list {
                        follow(&client, &followed, s.id.clone(), &tx);
                    }
                    let _ = tx.send(Update::Sessions(list)).await;
                }
                if let Ok(g) = client.list_groups().await {
                    let _ = tx.send(Update::Groups(g)).await;
                }
                continue;
            }
            Err(RecvError::Closed) => {
                let _ = tx
                    .send(Update::Error("skiffd closed the connection".into()))
                    .await;
                return;
            }
        };
        match &event {
            Event::SessionCreated { session } => {
                follow(&client, &followed, session.id.clone(), &tx)
            }
            Event::SessionRemoved { session } => {
                followed.0.lock().unwrap().remove(session);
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
        let cmd = match cmd {
            Command::Tree(inner)
                if scope.live()
                    && crate::launch::tree_writes()
                    && matches!(
                        *inner,
                        Command::Create(..)
                            | Command::Rename(..)
                            | Command::SaveGroup(_)
                            | Command::DeleteGroup(_)
                            | Command::Kill(_)
                    ) =>
            {
                *inner
            }
            Command::Projects | Command::Agents(None) => cmd,
            _ if scope.live() => {
                let _ = tx
                    .send(Update::Error("Live tree is read-only".into()))
                    .await;
                continue;
            }
            _ => cmd,
        };
        // A command that reads or writes this computer's files is not for a
        // remote Host: it is refused, and nothing runs here in its place.
        if let Scope::Remote { name } = &scope
            && let Some(what) = local_only(&cmd)
        {
            if let Command::Peek(_, preview) = cmd {
                let why = format!("{what} of {name} are not available in this app.");
                let _ = tx.send(Update::Peeked(preview, Err(why))).await;
            } else {
                let _ = tx
                    .send(Update::Error(format!(
                        "{what} of {name} are not available in this app."
                    )))
                    .await;
            }
            continue;
        }
        let result = match cmd {
            Command::Tree(_) => Err(anyhow::anyhow!("Invalid tree request")),
            Command::Resize(id, cols, rows) => client.resize(&id, cols, rows).await,
            Command::Create(spec, split) => open(&client, &tx, &followed, *spec, split).await,
            Command::Seen(id) => client.seen(&id).await,
            Command::Peek(spec, preview) => {
                let started = client.create_session(*spec).await;
                if let Ok(info) = &started {
                    follow(&client, &followed, info.id.clone(), &tx);
                }
                let _ = tx
                    .send(Update::Peeked(preview, started.map_err(|e| e.to_string())))
                    .await;
                Ok(())
            }
            Command::Kill(ids) => end_sessions(&client, ids).await,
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
                                AgentEdit::Remove(id) => config::remove_agent(&id),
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
pub(crate) async fn end_sessions(client: &Client, ids: Vec<String>) -> Result<()> {
    let mut result = Ok(());
    for id in ids {
        // A session that ended by itself is gone already: no error.
        if let Err(e) = client.kill(&id).await
            && !e.to_string().contains("no such session")
        {
            result = Err(e);
        }
    }
    result
}

/// What a command needs of this computer's files, if anything: a remote Host
/// has its own, and this client cannot reach them.
fn local_only(cmd: &Command) -> Option<&'static str> {
    match cmd {
        Command::AddProject(..) => Some("The projects"),
        Command::Agents(Some(_)) => Some("The agent settings"),
        // A preview runs a tool on a file of this computer.
        Command::Peek(..) => Some("File previews"),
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
                .ok_or_else(|| anyhow::anyhow!("Group closed"))?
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
            "Pane closed"
        );
        ensure!(group.layout.sessions().len() < 4, "Group is full");
        target = Some((group, split));
    }
    if let Some((gid, slot)) = &into_slot {
        ensure!(
            client
                .list_groups()
                .await?
                .iter()
                .any(|g| g.id == *gid && g.layout.sessions().contains(slot)),
            "Empty pane closed"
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
                "Pane closed. The new session opened separately.".into(),
            ))
            .await?;
        }
    }
    tx.send(Update::Open(Box::new(info), saved)).await?;
    follow(client, followed, id, tx);
    Ok(())
}

fn follow(client: &Arc<Client>, followed: &Followed, id: String, tx: &Sender<Update>) {
    if !followed.0.lock().unwrap().insert(id.clone()) {
        return;
    }
    let tasks = followed.1.clone();
    let (client, followed, tx) = (client.clone(), followed.0.clone(), tx.clone());
    tasks.spawn(async move {
        let mut output = client.output(&id);
        loop {
            if let Err(e) = client.subscribe(&id).await {
                followed.lock().unwrap().remove(&id);
                // A session that ended before the subscribe is no error.
                if !e.to_string().contains("no such session") {
                    let _ = tx.send(Update::Error(e.to_string())).await;
                }
                return;
            }
            loop {
                match output.recv().await {
                    Ok(event) => {
                        if tx.send(Update::Event(event)).await.is_err() {
                            return;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        // Subscribe again: the daemon sends a fresh snapshot.
                        output.clear();
                        break;
                    }
                    Err(RecvError::Closed) => {
                        followed.lock().unwrap().remove(&id);
                        return;
                    }
                }
            }
        }
    });
}

pub fn shell_spec(cwd: Option<PathBuf>, cols: u16, rows: u16) -> SessionSpec {
    SessionSpec {
        cwd,
        cols,
        rows,
        ..Default::default()
    }
}

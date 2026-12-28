//! Tokio owns socket I/O. Only the GPUI thread touches the terminal grids.
use std::sync::Arc;

use anyhow::{Result, ensure};
use async_channel::{Receiver, Sender};
use skiff_client::Client;
use skiff_core::{
    group::{Group, Layout, SplitDir},
    protocol::Event,
    session::{SessionInfo, SessionSpec, SessionState},
    socket, state,
};
use tokio::sync::broadcast::error::RecvError;

pub enum Command {
    Resize(String, u16, u16),
    Shell(Option<Split>),
}

pub struct Split {
    pub session: String,
    pub dir: SplitDir,
    pub group: Option<String>,
}

pub enum Update {
    Open(Box<SessionInfo>, Option<Group>),
    Event(Event),
    Error(String),
}

pub struct Connection {
    pub client: Arc<Client>,
    pub commands: Sender<Command>,
    pub sessions: Vec<SessionInfo>,
    pub groups: Vec<Group>,
}

async fn shell(client: &Client) -> Result<SessionInfo> {
    client
        .create_session(SessionSpec {
            cols: 100,
            rows: 32,
            ..Default::default()
        })
        .await
}

pub async fn connect() -> Result<(Connection, Receiver<Update>)> {
    let path = socket::socket_path();
    ensure!(
        state::private_dir().is_some() && !state::is_live(&path.canonicalize()?),
        "Set SKIFF_SOCKET to a private skiffd socket"
    );
    let client = Arc::new(Client::connect(&path).await?);
    let mut sessions = client.list_sessions().await?;
    sessions.retain(|s| s.state != SessionState::Done);
    if sessions.is_empty() {
        sessions.push(shell(&client).await?);
    }
    let groups = client.list_groups().await?;
    let (tx, updates) = async_channel::bounded(256);
    let (commands, rx) = async_channel::unbounded();
    for session in &sessions {
        follow(client.clone(), session.id.clone(), tx.clone());
    }
    let mut events = client.events();
    let notices = tx.clone();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(
                    e @ (Event::Exit { .. } | Event::Title { .. } | Event::SessionRemoved { .. }),
                ) => {
                    if notices.send(Update::Event(e)).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
                _ => (),
            }
        }
    });
    tokio::spawn(run(client.clone(), rx, tx));
    Ok((
        Connection {
            client,
            commands,
            sessions,
            groups,
        },
        updates,
    ))
}

async fn run(client: Arc<Client>, rx: Receiver<Command>, tx: Sender<Update>) {
    while let Ok(cmd) = rx.recv().await {
        let result = match cmd {
            Command::Resize(id, cols, rows) => client.resize(&id, cols, rows).await,
            Command::Shell(split) => open(&client, &tx, split).await,
        };
        if let Err(e) = result {
            let _ = tx.send(Update::Error(e.to_string())).await;
        }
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

async fn open(client: &Arc<Client>, tx: &Sender<Update>, split: Option<Split>) -> Result<()> {
    let mut target = None;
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
                cwd: None,
                layout: Layout::Pane {
                    session: split.session.clone(),
                },
            }
        };
        ensure!(
            group.layout.sessions().contains(&split.session),
            "Pane closed"
        );
        target = Some((group, split));
    }
    let info = shell(client).await?;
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
    tx.send(Update::Open(Box::new(info), saved)).await?;
    follow(client.clone(), id, tx.clone());
    Ok(())
}

fn follow(client: Arc<Client>, id: String, tx: Sender<Update>) {
    tokio::spawn(async move {
        let mut output = client.output(&id);
        loop {
            if let Err(e) = client.subscribe(&id).await {
                let _ = tx.send(Update::Error(e.to_string())).await;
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
                        output.clear();
                        break;
                    }
                    Err(RecvError::Closed) => {
                        let _ = tx.send(Update::Error("Session stream closed".into())).await;
                        return;
                    }
                }
            }
        }
    });
}

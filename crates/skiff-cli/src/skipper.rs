//! `skiff skipper`: attach to the Skiff agent, or start it first. From any
//! terminal, an SSH login included.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use skiff_client::{
    agent_folder,
    skipper, Client,
};

use crate::attach;

/// How long a daemon this command started may take to answer.
const START: Duration = Duration::from_secs(10);

pub async fn run(socket: &Path, no_attach: bool) -> Result<()> {
    let c = connect_or_start(socket).await?;
    let info = c.daemon_info().await?;
    if info.protocol < skiff_core::PROTOCOL && !skiff_core::compatible_protocol(info.protocol) {
        bail!("skiffd {} is too old for this skiff. {}", info.version, crate::daemon::advice(&c, &info).await);
    }
    let Some(found) = skipper::open(&c, skipper::Open::Start).await? else {
        bail!("skiffd did not start the Skiff agent");
    };
    let s = found.session;
    let name = s.name.clone().unwrap_or_else(|| s.label.clone());
    // This session alone changes the ledger from now on.
    if let Err(e) = crate::ledger::claim(socket, &s.id) {
        eprintln!("skiff: {e:#}");
    }
    let exe = std::env::current_exe().context("find this skiff binary")?;
    if let Err(e) = skipper::start_watch(socket, &exe, &s.id, true) {
        eprintln!("skiff: {name} runs, but its watcher did not start: {e:#}");
    }
    if no_attach {
        println!("{}", s.id);
        return Ok(());
    }
    if found.created {
        eprintln!("skiff: started {name}");
    } else if found.typed {
        eprintln!("skiff: started the agent in {name}'s shell");
    }
    attach::attach(&c, &s.id, None).await
}

/// `skiff skipper --project`: finds or starts the project Skipper of
/// `project`, then attaches unless `no_attach`.
pub async fn run_project(socket: &Path, project: &str, no_attach: bool) -> Result<()> {
    let c = connect_or_start(socket).await?;
    let ps = start_project(socket, &c, project).await?;
    let s = ps.session;
    if ps.created {
        match greet(&c, &s.id, &skipper::first_message(&skiff_core::config::load()?, &skipper::Scope::Project(project.to_string()))?).await? {
            0 => {}
            code => bail!("the {project} Skipper started, but its first message did not go in (exit {code}). Tell it to read {}", ps.dir.join(skipper::SKIPPER_FILE).display()),
        }
    }
    if no_attach {
        println!("{}", s.id);
        return Ok(());
    }
    if ps.created {
        eprintln!("skiff: started the {project} Skipper");
    }
    attach::attach(&c, &s.id, None).await
}

/// Finds or starts the project Skipper of `project`, and the watcher, which
/// follows project Skippers too. A new one has no message yet: see [`greet`].
pub async fn start_project(socket: &Path, c: &Client, project: &str) -> Result<skipper::ProjectSkipper> {
    let ps = skipper::open_project(c, project).await?;
    let exe = std::env::current_exe().context("find this skiff binary")?;
    if let Err(e) = skipper::start_watch(socket, &exe, &ps.session.id, true) {
        eprintln!("skiff: the {project} Skipper runs, but the watcher did not start: {e:#}");
    }
    Ok(ps)
}

/// `skiff skipper --fleet`: finds or starts the fleet Skipper of `fleet`,
/// then attaches unless `no_attach`. Project Skippers in the fleet are
/// taken over after a y/N, or at once with `yes`.
pub async fn run_fleet(socket: &Path, fleet: &str, no_attach: bool, yes: bool) -> Result<()> {
    let c = connect_or_start(socket).await?;
    let fs = start_fleet(socket, &c, fleet, Over::Ask { yes }).await?;
    let s = fs.skipper.session;
    if fs.skipper.created {
        let mut text = skipper::first_message(&skiff_core::config::load()?, &skipper::Scope::Fleet(fleet.to_string()))?;
        if !fs.taken.is_empty() {
            text = format!("{text} {}", skiff_client::fleet::line(fleet, &fs.taken));
        }
        match greet(&c, &s.id, &text).await? {
            0 => {}
            code => bail!("the {fleet} Skipper started, but its first message did not go in (exit {code}). Tell it to read {}", fs.skipper.dir.join(skipper::SKIPPER_FILE).display()),
        }
    }
    if no_attach {
        println!("{}", s.id);
        return Ok(());
    }
    if fs.skipper.created {
        eprintln!("skiff: started the {fleet} Skipper");
    }
    attach::attach(&c, &s.id, None).await
}

/// What [`start_fleet`] does with project Skippers in the fleet.
pub enum Over {
    /// Name them and ask y/N on the terminal; `yes` takes them over at once.
    Ask { yes: bool },
    /// Refuse: a hand-off cannot stop agents.
    Refuse,
}

/// A fleet Skipper found or started, and what it took over.
pub struct FleetStart {
    pub skipper: skipper::ProjectSkipper,
    pub taken: Vec<skiff_client::fleet::Taken>,
}

/// Finds or starts the fleet Skipper of `fleet`, and the watcher. Project
/// Skippers in the fleet are taken over as `over` says. A new one has no
/// message yet: see [`greet`].
pub async fn start_fleet(socket: &Path, c: &Client, fleet: &str, over: Over) -> Result<FleetStart> {
    let cfg = skiff_core::config::load()?;
    let all = c.list_sessions().await?;
    let file = skiff_client::ledger::path()?;
    let taken = skiff_client::fleet::taken(&cfg, &all, &file, fleet, None)?;
    if !taken.is_empty() {
        let names = taken.iter().map(|t| t.project.as_str()).collect::<Vec<_>>().join(", ");
        match over {
            Over::Refuse => bail!("{fleet} has project Skippers: {names}. Start the {fleet} Skipper from the fleet's menu in Skiff, or hand off to one project"),
            Over::Ask { yes: false } => {
                use std::io::IsTerminal;
                if !std::io::stdin().is_terminal() {
                    bail!("{fleet} has project Skippers: {names}. Run this in a terminal to answer, or add --yes");
                }
                eprintln!("{}", skiff_client::fleet::summary(&taken));
                if !ask(&format!("Start the {fleet} Skipper?"))? {
                    bail!("Nothing changed");
                }
            }
            Over::Ask { yes: true } => {}
        }
    }
    let ps = skipper::open_fleet(c, fleet).await?;
    let exe = std::env::current_exe().context("find this skiff binary")?;
    if let Err(e) = skipper::start_watch(socket, &exe, &ps.session.id, true) {
        eprintln!("skiff: the {fleet} Skipper runs, but the watcher did not start: {e:#}");
    }
    let taken = if taken.is_empty() { taken } else { skiff_client::fleet::takeover(c, socket, fleet, None, !ps.created).await? };
    for t in &taken {
        eprintln!("skiff: the {fleet} Skipper took over the {} Skipper", t.project);
    }
    Ok(FleetStart { skipper: ps, taken })
}

/// How many screen lines of the Skipper a takeover prints.
const LAST_LINES: usize = 15;

/// `skiff skipper takeover`: Admiral takes over the project Skipper of
/// `project`, or the fleet Skipper of `fleet` (see
/// [`skiff_client::takeover`]), then prints what moved.
pub async fn takeover(socket: &Path, project: Option<String>, fleet: Option<String>) -> Result<()> {
    let c = Client::connect(socket).await.context("skiffd does not answer. Start it with `skiff skipper`")?;
    crate::ledger::check_admiral(socket).await?;
    let cfg = skiff_core::config::load()?;
    let scope = match (project, fleet) {
        (Some(p), _) if p == skiff_client::ledger::GRAND || skipper::scope_fleet(&p).is_some() => {
            bail!("{p} is no project name. Name a fleet with --fleet. Nothing changed")
        }
        (Some(p), _) => p,
        (None, Some(f)) if skipper::is_fleet(&cfg, &f) => skipper::fleet_scope(&f),
        (None, Some(f)) => bail!("no fleet is named {f}. Nothing changed"),
        (None, None) => bail!("name a --project or a --fleet"),
    };
    let all = c.list_sessions().await?;
    let s = skipper::find_project(&all, &scope).cloned();
    // Read the screen first: an idle Skipper ends at the takeover.
    let screen = match &s {
        Some(s) => crate::peek::screen(&c, s, None).await.unwrap_or_else(|e| vec![format!("(no screen: {e:#})")]),
        None => Vec::new(),
    };
    let (m, end) = skiff_client::takeover::takeover(&c, &scope, s.as_ref()).await?;
    print!("{}", report(&cfg, &m, s.as_ref(), end, &all, &screen));
    Ok(())
}

/// What `skiff skipper takeover` prints.
fn report(
    cfg: &skiff_core::config::Config,
    m: &skiff_client::takeover::Moved,
    s: Option<&skiff_core::session::SessionInfo>,
    end: skiff_client::takeover::End,
    all: &[skiff_core::session::SessionInfo],
    screen: &[String],
) -> String {
    use skiff_client::takeover::{who, End};
    use std::fmt::Write;
    let short = crate::print::short_id;
    let who = who(&m.scope);
    let main = skipper::name(cfg);
    let mut out = String::new();
    let session = s.map(|s| format!(" (session {})", short(&s.id))).unwrap_or_default();
    let ending = match end {
        End::None => "It does not run.",
        End::Now => "It was idle and ended.",
        End::AtIdle => "It ends at its next idle.",
    };
    let _ = writeln!(out, "{main} took over the {who} Skipper{session}. {ending}");
    let _ = writeln!(out, "Rows: {} open, {} done or closed. All are {main}'s now.", m.open.len(), m.closed);
    for i in &m.open {
        let pane = i.pane.as_deref().map(|p| format!("pane {}", short(p))).unwrap_or_default();
        let _ = writeln!(out, "  {:<8}  {:<7}  {:<7}  {:<13}  {}", i.uid, i.kind, i.state, pane, i.title);
    }
    if m.notes > 0 {
        let _ = writeln!(out, "Notes: {} waiting. They go to {main} now.", m.notes);
    }
    if !m.handoffs.is_empty() {
        let _ = writeln!(out, "Hand-offs closed: {}. The tasks under them are {main}'s.", m.handoffs.join(", "));
    }
    let panes = m.panes();
    if !panes.is_empty() {
        let _ = writeln!(out, "Panes: [watch] lines for these panes go to {main} now.");
        for p in panes {
            let found = skiff_client::ledger::session_of(all, p);
            let name = found.map(crate::resolve::display_name).unwrap_or_default();
            let state = match found {
                Some(f) => format!("{:?}", f.state).to_lowercase(),
                None => "gone".into(),
            };
            let _ = writeln!(out, "  {:<8}  {:<7}  {name}", short(p), state);
        }
    }
    let lines: Vec<&String> = screen.iter().filter(|l| !l.trim().is_empty()).collect();
    if !lines.is_empty() {
        let _ = writeln!(out, "Last screen lines of the {who} Skipper:");
        for l in &lines[lines.len().saturating_sub(LAST_LINES)..] {
            let _ = writeln!(out, "  | {l}");
        }
    }
    out
}

/// `skiff skipper template`: list, diff or apply. No daemon needed.
pub fn template(cmd: crate::TemplateCmd) -> Result<()> {
    use crate::TemplateCmd as T;
    let cfg = skiff_core::config::load()?;
    match cmd {
        T::Ls => {
            for f in skipper::instructions(&cfg)? {
                let status = serde_json::to_value(f.status)?;
                println!("{}  {}  {}", f.scope.arg(), status.as_str().unwrap_or_default(), f.file);
            }
        }
        T::Diff { scope } => print!("{}", skipper::template_diff(&cfg, &template_scope(&cfg, &scope)?)?),
        T::Apply { scope } => {
            let scope = template_scope(&cfg, &scope)?;
            let file = scope.file();
            if skipper::template_diff(&cfg, &scope)?.is_empty() {
                println!("{file} is the same as its template. Nothing changed.");
                return Ok(());
            }
            let had_file = skipper::file_status(&cfg, &scope)?.status != skipper::Status::None;
            skipper::reset_file(&cfg, &scope)?;
            if had_file {
                println!("{file} now holds the template. The old file is {file}.bak.");
            } else {
                println!("{file} now holds the template.");
            }
        }
    }
    Ok(())
}

/// Reads the SCOPE of `skiff skipper template`: `agents`, or a project or
/// fleet as `skiff ledger handoff` reads it.
fn template_scope(cfg: &skiff_core::config::Config, arg: &str) -> Result<skipper::Scope> {
    use crate::ledger::Scope as L;
    if arg == "agents" {
        return Ok(skipper::Scope::Skipper);
    }
    Ok(match crate::ledger::scope(cfg, arg)? {
        L::Project(p) => skipper::Scope::Project(p),
        L::Fleet(f) => skipper::Scope::Fleet(f),
    })
}

/// How long a new agent has to show its input box.
const READY: Duration = Duration::from_secs(90);

/// Waits until the new agent in `id` shows its input box, then sends
/// `text` with Enter. Returns `send`'s exit code.
async fn greet(c: &Client, id: &str, text: &str) -> Result<i32> {
    let s = ready(c, id).await?;
    crate::sessions::send_to(c, &s, crate::sessions::Send { text: &[text.to_string()], enter: true, raw: false, shell: false, stdin: false }).await
}

/// The session `id` once a known agent is in front, idle, with its input
/// box showing. Fails when it ends, or after [`READY`].
pub async fn ready(c: &Client, id: &str) -> Result<skiff_core::session::SessionInfo> {
    use skiff_core::session::SessionState;
    let since = Instant::now();
    loop {
        let all = c.list_sessions().await?;
        let Some(s) = all.into_iter().find(|s| s.id == id) else { bail!("session {id} is gone") };
        if s.state == SessionState::Done {
            bail!("session {id} exited before its agent was ready");
        }
        if crate::watch::hold(&s, skiff_core::session::now_ms()).is_none() {
            return Ok(s);
        }
        if since.elapsed() > READY {
            bail!("the agent in session {id} was not ready for input within {}s", READY.as_secs());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Connects. With no daemon at the socket, starts one, as the app does.
async fn connect_or_start(socket: &Path) -> Result<Client> {
    if let Ok(c) = Client::connect(socket).await {
        return crate::check_daemon(c).await;
    }
    // One start at a time: a second `skiff skipper` waits here, then finds
    // the daemon the first one started.
    let _lock = start_lock(socket).await?;
    if let Ok(c) = Client::connect(socket).await {
        return crate::check_daemon(c).await;
    }
    start_daemon(socket)?;
    let since = Instant::now();
    loop {
        if let Ok(c) = Client::connect(socket).await {
            if c.daemon_info().await.is_ok() {
                return crate::check_daemon(c).await;
            }
        }
        if since.elapsed() > START {
            bail!("skiffd did not start at {}; see {}", socket.display(), socket.with_extension("log").display());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The lock beside the socket that a daemon start holds. It frees itself
/// when this process ends.
async fn start_lock(socket: &Path) -> Result<std::fs::File> {
    let path = socket.with_extension("start.lock");
    // The socket's folder: every creator makes it 0700, as skiffd does.
    skiff_core::socket::prepare_socket_dir(&path).with_context(|| format!("prepare the folder of {}", socket.display()))?;
    let f = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    let since = Instant::now();
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(std::fs::TryLockError::WouldBlock) if since.elapsed() < START => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(std::fs::TryLockError::WouldBlock) => bail!("another skiff is starting skiffd at {}", socket.display()),
            Err(std::fs::TryLockError::Error(e)) => return Err(e).with_context(|| format!("lock {}", path.display())),
        }
    }
}

/// `SKIFF_DAEMON`, else the `skiffd` beside this binary, else the one on `PATH`.
fn daemon_binary() -> PathBuf {
    if let Some(p) = std::env::var_os("SKIFF_DAEMON") {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name("skiffd"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("skiffd"))
}

/// Starts skiffd on `socket` apart from this login: its own scope, session
/// and keyring (see [`skipper::outliving`] and [`skipper::detach`]), so it
/// outlives this terminal and an SSH logout. Logs beside the socket, as the app does.
fn start_daemon(socket: &Path) -> Result<()> {
    let log = socket.with_extension("log");
    // The socket's folder: every creator makes it 0700, as skiffd does.
    skiff_core::socket::prepare_socket_dir(&log).with_context(|| format!("prepare the folder of {}", socket.display()))?;
    // Keep the last daemon's log: it saw what the new one restores.
    let _ = std::fs::rename(&log, log.with_extension("log.1"));
    let file = std::fs::File::create(&log).with_context(|| format!("create {}", log.display()))?;
    let bin = daemon_binary();
    let mut cmd = skipper::outliving(&bin, &skipper::unit_for("skiffd", socket));
    cmd.env("SKIFF_SOCKET", socket).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::from(file));
    skipper::detach(&mut cmd);
    let mut child = cmd.spawn().with_context(|| format!("start {}", bin.display()))?;
    // It forks nothing: reap it if it ends while this command runs.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// `skiff skipper --move-to PATH`: Settings › Disk use › Folder › Move…
/// as text. Checks, asks, then moves the agent's folder (see
/// [`agent_folder::run`]). Never without a terminal to ask in: there is no
/// `--yes`.
pub async fn move_to(socket: &Path, path: &Path, dry_run: bool) -> Result<()> {
    let cwd = std::env::current_dir().context("find this folder")?;
    let to = agent_folder::resolve(&path.to_string_lossy(), &cwd, &skipper::home()?)?;
    let c = Client::connect(socket).await.context("skiffd does not answer. Start it with `skiff skipper`, then move")?;
    let cfg = skiff_core::config::load()?;
    let from = skipper::folder(&cfg)?;
    println!("From  {}\nTo    {}", from.display(), to.display());
    agent_folder::check(&cfg, &skiff_client::skipper::real(&from), &to, &c.list_sessions().await?)?;
    if dry_run {
        return Ok(());
    }
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        bail!("--move-to asks before it moves the folder. Run it in a terminal, or use --dry-run");
    }
    if !ask("Move the agent folder? The Skipper sessions end.")? {
        return Ok(());
    }
    let m = agent_folder::run(&c, &to).await?;
    println!("The agent folder is {}.", m.to.display());
    if let Some(w) = &m.warning {
        eprintln!("skiff: {w}");
    }
    Ok(())
}

/// A yes or no on the terminal. No is the default.
/// Asks `question` on the terminal. True on y or yes.
pub(crate) fn ask(question: &str) -> Result<bool> {
    use std::io::Write;
    eprint!("{question} [y/N] ");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(matches!(line.trim(), "y" | "Y" | "yes"))
}

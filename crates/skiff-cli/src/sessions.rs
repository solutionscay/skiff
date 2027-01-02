//! Session commands: ls, new, send, rename, kill.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use skiff_client::Client;
use skiff_core::{
    config::TaskTypes,
    group::Group,
    project::AgentInfo,
    session::{Role, SessionInfo, SessionSpec, SessionState},
    tasks::Start,
};

use crate::{callsign::callsign, groups, layout::Side, ledger, print, resolve};

mod interrupt;
mod send;

pub use interrupt::{box_text, interrupt, stop_turn, CAUSE_BOX, NOT_STOPPED};
pub use send::{agent_send, enter_keys, is_agent, refusal_after_stop, send, send_to, send_to_outcome, waiting_msg, Miss, Outcome, Send, Unconfirmed, NO_TURN, PASTE_UNSEEN};

/// Sessions in a stable order: oldest first, then by id. Tools in the app's
/// peek are not sessions to the user, so they are left out.
pub async fn sorted(c: &Client) -> Result<Vec<SessionInfo>> {
    Ok(in_order(c.list_sessions().await?))
}

/// Oldest first, without the peek tools.
pub fn in_order(mut all: Vec<SessionInfo>) -> Vec<SessionInfo> {
    all.retain(|s| !s.peek);
    all.sort_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.id.cmp(&b.id)));
    all
}

pub async fn ls(c: &Client, json: bool) -> Result<()> {
    let all = sorted(c).await?;
    if json {
        return print::json(&all);
    }
    let rows: Vec<Vec<String>> = all
        .iter()
        .map(|s| {
            let mut cmd = s.command.clone();
            for a in &s.args {
                cmd.push(' ');
                cmd.push_str(a);
            }
            vec![
                print::short_id(&s.id).to_string(),
                resolve::display_name(s).to_string(),
                state_text(s),
                role(s.role).to_string(),
                print::tilde(&s.cwd),
                cmd,
            ]
        })
        .collect();
    print::table(&["ID", "NAME", "STATE", "ROLE", "CWD", "COMMAND"], &rows);
    Ok(())
}

pub fn state(s: SessionState) -> &'static str {
    match s {
        SessionState::Working => "working",
        SessionState::Waiting => "waiting",
        SessionState::Idle => "idle",
        SessionState::Done => "done",
    }
}

/// The state, with what the program reports about it (OSC 7501): what a
/// waiting program waits for, a turn's result, its progress, a long silence.
fn state_text(s: &SessionInfo) -> String {
    let word = state(s.state);
    let Some(p) = &s.program_status else { return word.to_string() };
    match p.state.as_str() {
        "blocked" => match &p.kind {
            Some(kind) => format!("{word} ({kind})"),
            None => word.to_string(),
        },
        "done" => format!("{word} (done)"),
        "error" => format!("{word} (failed)"),
        "working" if p.stalled => format!("{word} (no output)"),
        "working" => match p.progress {
            Some(n) => format!("{word} {n}%"),
            None => word.to_string(),
        },
        _ => word.to_string(),
    }
}

pub fn role(r: Role) -> &'static str {
    match r {
        Role::Agent => "agent",
        Role::Task => "task",
        Role::Server => "server",
        Role::Shell => "shell",
    }
}

pub struct New {
    pub name: Option<String>,
    pub cwd: Option<PathBuf>,
    pub agent: Option<String>,
    /// A `[skiff_agent.tasks]` row: its agent with its model.
    pub task_type: Option<String>,
    /// With `task_type`: this model in place of the row's.
    pub model: Option<String>,
    pub role: Option<Role>,
    pub command: Vec<String>,
}

/// Builds the spec the way the app's `newSession` does, so the sidebar
/// shows a CLI session like one made from the + menu.
pub async fn spec(c: &Client, o: New) -> Result<SessionSpec> {
    let here = std::env::current_dir().context("current directory")?;
    let cwd = match &o.cwd {
        Some(d) => here.join(d),
        None => here,
    };
    if !cwd.is_dir() {
        bail!("{} is not a directory", cwd.display());
    }
    // `SessionSpec::default()` has 0x0; serde's 120x40 default applies only
    // when decoding. Use the app's size for a pane it has not measured.
    let mut spec = SessionSpec {
        cwd: Some(cwd),
        cols: 120,
        rows: 40,
        ..SessionSpec::default()
    };
    if o.model.is_some() && o.agent.is_none() && o.task_type.is_none() {
        bail!("--model needs --type or --agent");
    }
    let mut flags = Vec::new();
    let words: Vec<String> = if o.task_type.is_some() || o.agent.is_some() {
        let cfg = skiff_core::config::load();
        // A task type reads its rows and its instruction file in the agent's folder.
        let (rows, dir) = match o.task_type {
            Some(_) => {
                let cfg = cfg.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?;
                (cfg.skiff_agent.tasks.clone(), skiff_client::skipper::folder(cfg)?)
            }
            None => Default::default(),
        };
        let agents = c.list_agents().await?;
        let start = agent_line(&agents, &rows, &o, &dir)?;
        if !start.env.is_empty() {
            needs_env(c, start.agent).await?;
        }
        // The image cache's read flag goes after the model, as one argv word each.
        flags = cfg.map(|cfg| skiff_client::cache::flags(&cfg, start.agent)).unwrap_or_default();
        spec.env = start.env;
        start.words
    } else {
        o.command
    };
    let agent = o.agent.is_some() || o.task_type.is_some();
    spec.role = o.role.unwrap_or(if agent { Role::Agent } else { Role::Shell });
    if let Some((first, rest)) = words.split_first() {
        spec.command = Some(first.clone());
        spec.args = rest.to_vec();
        spec.args.extend(flags);
    }
    if spec.role == Role::Agent {
        // The app gives an agent a call sign as both label and name.
        let label = match (o.name, &o.task_type) {
            (Some(n), _) => n,
            // A task type names its session after the type.
            (None, Some(t)) => {
                let live = c.list_sessions().await?;
                numbered(t, live.iter().filter(|s| s.state != SessionState::Done).flat_map(|s| [s.label.as_str()].into_iter().chain(s.name.as_deref())))
            }
            (None, None) => {
                let live = c.list_sessions().await?;
                callsign(live.iter().map(|s| s.label.as_str()))
            }
        };
        spec.name = Some(label.clone());
        spec.label = label;
    } else {
        // Empty label: the daemon uses the program's file name.
        spec.label = o.agent.unwrap_or_default();
        spec.name = o.name;
    }
    Ok(spec)
}

/// What `--type` or `--agent` starts: the person's command from Settings ›
/// Agents, else the built-in one, which keeps the agent's permission
/// prompts. A task type adds its model and its instruction file, read from
/// the agent's folder `dir`.
fn agent_line<'a>(agents: &'a [AgentInfo], rows: &TaskTypes, o: &New, dir: &Path) -> Result<Start<'a>> {
    if let Some(t) = &o.task_type {
        let start = skiff_core::tasks::start(rows, agents, t, o.model.as_deref(), dir)?;
        if !start.agent.installed {
            bail!("agent {:?} of task type {t} is not installed: {} is not on skiffd's PATH", start.agent.id, start.agent.command);
        }
        return Ok(start);
    }
    let id = o.agent.as_deref().unwrap_or_default();
    let Some(a) = agents.iter().find(|a| a.id == id) else {
        let ids: Vec<&str> = agents.iter().map(|a| a.id.as_str()).collect();
        bail!("no agent {id:?}; known: {}", ids.join(", "));
    };
    if !a.installed {
        bail!("agent {id:?} is not installed: {} is not on skiffd's PATH", a.command);
    }
    // A model adds the agent's model flag; an agent with none refuses it.
    let words = skiff_core::tasks::command(a, o.model.as_deref())?.split_whitespace().map(String::from).collect();
    Ok(Start { agent: a, words, env: vec![] })
}

/// The first skiffd that passes a session its variables. An older one drops
/// them, and the agent would start without its instruction file.
const ENV_SINCE: (u64, u64, u64) = (0, 6, 29);

/// Refuses a start that needs variables on a skiffd older than [`ENV_SINCE`].
async fn needs_env(c: &Client, a: &AgentInfo) -> Result<()> {
    let info = c.daemon_info().await?;
    let v: Vec<u64> = info.version.split(['.', '-', '+']).take(3).map(|n| n.parse().unwrap_or(0)).collect();
    if (v.first().copied().unwrap_or(0), v.get(1).copied().unwrap_or(0), v.get(2).copied().unwrap_or(0)) < ENV_SINCE {
        bail!("skiffd {} cannot give {} its instruction file. {}", info.version, a.id, crate::daemon::advice(c, &info).await);
    }
    Ok(())
}

/// `name`, else `name 2`, `name 3` and on: the first one no live session uses.
pub fn numbered<'a>(name: &str, used: impl IntoIterator<Item = &'a str>) -> String {
    let used: std::collections::HashSet<&str> = used.into_iter().collect();
    (1..)
        .map(|n| if n == 1 { name.to_string() } else { format!("{name} {n}") })
        .find(|n| !used.contains(n.as_str()))
        .expect("a free name")
}

/// Starts a session. With `group`, the group is found first, so a typo
/// starts nothing.
pub async fn new(c: &Client, o: New, group: Option<&str>, split: Option<Side>, json: bool) -> Result<()> {
    create(c, o, &Place { group, split, json }).await.map(|_| ())
}

/// Where `new` puts the session, and how it prints it.
pub struct Place<'a> {
    pub group: Option<&'a str>,
    pub split: Option<Side>,
    pub json: bool,
}

/// `new --task`: the session starts, and once its agent is ready, the task
/// goes in as a ledger task, as `ledger add --send --enter` does. The exit
/// code is `send`'s.
pub async fn new_with_task(c: &Client, socket: &std::path::Path, o: New, at: Place<'_>, task: String, person: bool, exact_session: bool) -> Result<i32> {
    if o.agent.is_none() && o.task_type.is_none() {
        anyhow::bail!("--task needs --type or --agent. Nothing started");
    }
    let task_type = o.task_type.clone();
    // With --json, stdout is one document, printed at the end: it names the
    // session also when its task did not go in.
    let json = at.json;
    if json {
        crate::ledger::lines_to_stderr();
    }
    let info = if json { create_quiet(c, o, &at).await? } else { create(c, o, &at).await? };
    let mut inserted = None;
    let sent = async {
        let expect_gen = exact_session.then(|| crate::ledger::send_generation(&info)).transpose()?;
        crate::skipper::ready(c, &info.id).await?;
        let add = crate::args::LedgerCmd::Add {
            pane: Some(info.id.clone()),
            task,
            title: None,
            plan: false,
            parent: None,
            project: None,
            state: None,
            result: None,
            reference: None,
            task_type,
            expect: None,
            send: true,
            enter: true,
            shell: false,
            replace: false,
            confirmed: Vec::new(),
            expect_gen,
            json: false,
        };
        crate::ledger::run_adding(socket, add, person, &mut inserted).await
    }.await;
    if !json {
        return sent;
    }
    let (code, error) = match &sent {
        Ok(code) => (*code, None),
        Err(e) => (1, Some(format!("{e:#}"))),
    };
    let task = task_doc(inserted.as_ref(), |uid| {
        let file = skiff_client::ledger::path().ok()?;
        skiff_client::ledger::by_uid(&file, uid).ok().flatten().map(|r| r.state)
    });
    let doc = if exact_session {
        let reason = sent.as_ref().err().and_then(crate::ledger::refusal_reason);
        serde_json::json!({ "reason": reason, "delivery": crate::ledger::conflict_delivery(reason), "session": info, "task": task, "code": code, "error": error })
    } else {
        let task = inserted.as_ref().map(|i| serde_json::json!({ "uid": i.uid, "state": task["state"] }));
        serde_json::json!({ "session": info, "task": task, "code": code, "error": error })
    };
    print::json(&doc)?;
    Ok(code)
}

/// The `task` field of `new --task --json`: the row this call inserted,
/// with the pane and generation it was written with, and its state read by
/// that uid alone. No insert: no task. A state that cannot be read is
/// null; the uid stays.
fn task_doc(inserted: Option<&crate::ledger::Inserted>, state_of: impl FnOnce(&str) -> Option<String>) -> serde_json::Value {
    match inserted {
        Some(i) => serde_json::json!({ "uid": i.uid, "pane": i.pane, "generation": i.generation, "state": state_of(&i.uid) }),
        None => serde_json::Value::Null,
    }
}

/// `create` that prints nothing: `new --task --json` prints at the end.
async fn create_quiet(c: &Client, o: New, at: &Place<'_>) -> Result<skiff_core::session::SessionInfo> {
    create_with(c, o, at, false).await
}

async fn create(c: &Client, o: New, at: &Place<'_>) -> Result<skiff_core::session::SessionInfo> {
    create_with(c, o, at, true).await
}

async fn create_with(c: &Client, mut o: New, at: &Place<'_>, print: bool) -> Result<skiff_core::session::SessionInfo> {
    let (group, split, json) = (at.group, at.split, at.json);
    let target = match group {
        Some(arg) => {
            let all = c.list_groups().await?;
            let g = resolve::group(&all, arg)?.clone();
            groups::room(&g, &groups::Place { split, of: None })?;
            if o.cwd.is_none() {
                o.cwd = group_cwd(c, &g).await?;
            }
            Some((all, g))
        }
        None => None,
    };
    let spec = spec(c, o).await?;
    let info = c.create_session(spec).await?;
    if let Some((all, g)) = target {
        let live = c.list_sessions().await?;
        let place = groups::Place { split, of: None };
        if let Err(e) = groups::place(c, &all, g, &info.id, place, &live).await {
            eprintln!("skiff: started {} but did not place it", info.id);
            return Err(e);
        }
    }
    if print && json {
        print::json(&info)?;
    } else if print {
        println!("{}", info.id);
    }
    Ok(info)
}

/// Where the app starts a session in `g`: the group's folder, else the
/// folder of its first session. A folder that is gone counts as none.
async fn group_cwd(c: &Client, g: &Group) -> Result<Option<PathBuf>> {
    let dir = match (&g.cwd, crate::layout::filled(&g.layout).first()) {
        (Some(d), _) => Some(PathBuf::from(d)),
        (None, Some(first)) => c.list_sessions().await?.into_iter().find(|s| &s.id == first).map(|s| s.cwd),
        (None, None) => None,
    };
    Ok(dir.filter(|d| d.is_dir()))
}


pub async fn rename(c: &Client, arg: &str, name: &str) -> Result<()> {
    let all = c.list_sessions().await?;
    let s = resolve::session(&all, arg)?;
    c.rename_session(&s.id, name).await?;
    Ok(())
}

/// Clear the unread mark and acknowledge turns through the observed one.
pub async fn seen(c: &Client, arg: &str) -> Result<()> {
    let all = c.list_sessions().await?;
    let s = resolve::session(&all, arg).map_err(|err| {
        if arg.parse::<i64>().is_ok() {
            anyhow::anyhow!("{err}. For a notice number, run skiff inbox ack {arg}")
        } else {
            err
        }
    })?;
    c.seen(&s.id).await?;
    if let Some(db) = ledger::outbox::open(&ledger::path()?)? {
        ledger::outbox::seen(&db, s)?;
    }
    Ok(())
}

/// Ends the wait of the session `arg` when a send set it (`send not
/// confirmed: …`), and types nothing. Exit codes: 0 the wait ended, or the
/// session does not wait; 1 an error, or skiffd too old for it; 3 a wait
/// with another cause, kept for the person.
pub async fn unblock(c: &Client, socket: &Path, arg: &str) -> Result<i32> {
    let all = c.list_sessions().await?;
    let s = resolve::session(&all, arg)?;
    let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
    if let Some((code, msg)) = unblock_refusal(s) {
        eprintln!("skiff: {msg}");
        return Ok(code);
    }
    if let Err(e) = c.unblock(&s.id).await {
        let (code, msg) = unblock_failed(&who, &format!("{e:#}"));
        eprintln!("skiff: {msg}");
        return Ok(code);
    }
    println!("{who}: the wait ended. Nothing was typed.");
    // The task keeps its state: the text may or may not be in the box.
    if let Ok(open) = ledger::open_tasks() {
        for (_, r) in held(std::slice::from_ref(&s.id), &open, socket).into_iter().filter(|(_, r)| r.state == "blocked") {
            println!("Task {} stays blocked. Send it again with skiff ledger send {} --enter.", r.uid, r.uid);
        }
    }
    Ok(0)
}

/// `unblock`'s exit code and message when skiffd refused the request with
/// `error`. A skiffd older than the request cannot read it: "bad request".
pub(super) fn unblock_failed(who: &str, error: &str) -> (i32, String) {
    if error.starts_with("bad request") {
        return (1, "this skiffd has no unblock. Run `skiff daemon reload` after the update: it keeps every session. Nothing changed.".into());
    }
    // The wait changed after the check: another cause, kept for the person.
    let code = if error.contains("waits for the person") { 3 } else { 1 };
    (code, format!("{who}: {error}. Nothing changed."))
}

/// Why `unblock` must not end the wait of `s`, as an exit code and a
/// message. Only a wait that a send set ends; a person answers any other.
pub(super) fn unblock_refusal(s: &SessionInfo) -> Option<(i32, String)> {
    let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
    if s.state != SessionState::Waiting {
        return Some((0, format!("{who} is not waiting. Nothing changed.")));
    }
    let cause = s.waiting_cause.as_deref();
    if cause.is_some_and(|c| c.starts_with(skiff_core::protocol::SEND_NOT_CONFIRMED)) {
        return None;
    }
    let msg = send::waiting_msg(&resolve::display_name(s), &s.id, cause);
    Some((3, format!("{msg} unblock ends only a wait that a send set. Nothing changed.")))
}

/// The exit code of `new` or `group new` from a Skipper with no `--name`.
pub const UNNAMED: i32 = 2;

/// The hint for an unnamed session or group from a Skipper.
pub fn name_rule(group: bool) -> &'static str {
    if group {
        "a Skipper names each group: --name after the work it holds. Nothing started."
    } else {
        "a Skipper names each session: --name \"#N feature\" for one issue (#136 kanban and calendar), else 2 to 4 words for the task, without the project name. Nothing started."
    }
}

/// The caller (`$SKIFF_SESSION`) is a Skipper: Admiral, or a project or
/// fleet Skipper. A shell pane, an agent pane or a shell outside Skiff is not.
pub async fn coordinator_calls(c: &Client) -> Result<bool> {
    let Some(me) = std::env::var("SKIFF_SESSION").ok().filter(|s| !s.is_empty()) else { return Ok(false) };
    Ok(c.list_sessions().await?.iter().find(|s| s.id == me).is_some_and(is_coordinator))
}

pub(crate) fn is_coordinator(s: &SessionInfo) -> bool {
    s.coordinator || s.skipper.is_some()
}

/// `kill`'s exit code when a session has an open ledger task.
const KILL_HELD: i32 = 10;

/// Resolves every argument first, so a typo kills nothing. A session with an
/// open ledger task stops the whole kill, unless `force`.
pub async fn kill(c: &Client, socket: &Path, args: &[String], force: bool) -> Result<i32> {
    let all = c.list_sessions().await?;
    let mut ids: Vec<String> = Vec::new();
    for a in args {
        let id = resolve::session(&all, a)?.id.clone();
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if !force {
        let open = ledger::open_tasks()?;
        let held = held(&ids, &open, socket);
        if !held.is_empty() {
            for (id, r) in &held {
                let name = all.iter().find(|s| &s.id == *id).map(resolve::display_name).unwrap_or_default();
                let title = r.title.as_deref().unwrap_or(&r.task);
                eprintln!("skiff: {name} ({}) has open task {}: {title}", print::short_id(id), r.uid);
            }
            eprintln!("skiff: nothing killed. Close the tasks, or use --force.");
            return Ok(KILL_HELD);
        }
    }
    if !confirm_skippers(&all, &ids)? {
        eprintln!("skiff: nothing killed.");
        return Ok(1);
    }
    let mut failed = 0;
    for id in &ids {
        if let Err(e) = c.kill(id).await {
            eprintln!("skiff: kill {}: {e:#}", print::short_id(id));
            failed += 1;
        }
    }
    if failed > 0 {
        bail!("{failed} of {} sessions not killed", ids.len());
    }
    Ok(0)
}

/// With a terminal, asks y/N for each Skipper in `ids`: Admiral, a project
/// Skipper or a fleet Skipper. With no terminal, kills as before. False on a no.
fn confirm_skippers(all: &[SessionInfo], ids: &[String]) -> Result<bool> {
    use std::io::IsTerminal;
    let skippers: Vec<&SessionInfo> = ids.iter().filter_map(|id| all.iter().find(|s| &s.id == id)).filter(|s| is_coordinator(s)).collect();
    if skippers.is_empty() || !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Ok(true);
    }
    // The count is extra: a ledger that cannot be read leaves it out.
    let open = ledger::open_tasks().unwrap_or_default();
    for s in skippers {
        let scope = skipper_scope(s);
        let n = open.iter().filter(|r| r.owner == scope).count();
        if !crate::skipper::ask(&skipper_question(s, n))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The ledger owner of a Skipper: `grand` for Admiral, else its project or `fleet:<fleet>`.
fn skipper_scope(s: &SessionInfo) -> &str {
    if s.coordinator { ledger::GRAND } else { s.skipper.as_deref().unwrap_or_default() }
}

/// "Kill the skiff Skipper (1a2b3c4d), with 3 open ledger tasks?"
fn skipper_question(s: &SessionInfo, open: usize) -> String {
    let scope = skipper_scope(s);
    let what = if scope == ledger::GRAND {
        format!("{}, the Skiff agent", resolve::display_name(s))
    } else if let Some(fleet) = scope.strip_prefix("fleet:") {
        format!("the {fleet} fleet Skipper")
    } else {
        format!("the {scope} Skipper")
    };
    let tasks = match open {
        0 => String::new(),
        1 => ", with 1 open ledger task".into(),
        n => format!(", with {n} open ledger tasks"),
    };
    format!("Kill {what} ({}){tasks}?", print::short_id(&s.id))
}

/// Each of `ids` with an open task in `open` on this socket. A stored pane id
/// may be a prefix. A task on another daemon names another pane.
fn held<'a>(ids: &'a [String], open: &'a [ledger::Row], here: &Path) -> Vec<(&'a String, &'a ledger::Row)> {
    ids.iter()
        .flat_map(|id| {
            open.iter()
                .filter(move |r| r.socket_other_than(here).is_none() && r.pane_id.as_deref().is_some_and(|p| id.starts_with(p)))
                .map(move |r| (id, r))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use skiff_core::session::{SessionInfo, SessionState};
    use std::path::Path;

    use super::{agent_line, held, is_coordinator, numbered, skipper_question, unblock_failed, unblock_refusal, New};
    use super::send::{self, empty_box, paste_left, refusal, Miss, Seen};
    use skiff_core::{
        config::{TaskRow, TaskTypes},
        project::AgentInfo,
    };

    fn agent(id: &str, command: &str) -> AgentInfo {
        AgentInfo { id: id.into(), command: command.into(), default_command: id.into(), custom: false, installed: true, enabled: true, used_by: None, path: None, skip_approvals: Vec::new() }
    }

    fn new(agent: Option<&str>, task_type: Option<&str>) -> New {
        New { name: None, cwd: None, agent: agent.map(Into::into), task_type: task_type.map(Into::into), model: None, role: None, command: vec![] }
    }

    #[test]
    fn kill_is_held_by_an_open_task_on_this_daemon() {
        let here = Path::new("/run/skiff.sock");
        let ids = vec!["aaaa1111ffff".to_string(), "bbbb2222ffff".to_string()];
        let other = crate::ledger::Row { socket: Some("/run/other.sock".into()), ..crate::watch::tests::row(2, "u2", "bbbb2222", "sent", None) };
        let open = [crate::watch::tests::row(1, "u1", "aaaa1111", "blocked", None), other];
        let held = held(&ids, &open, here);
        // A stored prefix matches; a task on another daemon names another pane.
        assert_eq!(held.iter().map(|(id, r)| (id.as_str(), r.uid.as_str())).collect::<Vec<_>>(), [("aaaa1111ffff", "u1")]);
    }

    #[test]
    fn only_a_skipper_must_name_what_it_starts() {
        let shell = s("shell", SessionState::Idle, None);
        let agent = s("agent", SessionState::Idle, None);
        let admiral = SessionInfo { coordinator: true, ..agent.clone() };
        let project = SessionInfo { skipper: Some("skiff".into()), ..agent.clone() };
        let fleet = SessionInfo { skipper: Some("fleet:work".into()), ..agent.clone() };
        assert!(!is_coordinator(&shell) && !is_coordinator(&agent));
        assert!(is_coordinator(&admiral) && is_coordinator(&project) && is_coordinator(&fleet));
    }

    #[test]
    fn kill_names_a_skipper() {
        let agent = SessionInfo { id: "1a2b3c4d5e6f".into(), ..s("agent", SessionState::Idle, None) };
        let project = SessionInfo { skipper: Some("skiff".into()), ..agent.clone() };
        let fleet = SessionInfo { skipper: Some("fleet:work".into()), ..agent.clone() };
        assert_eq!(skipper_question(&project, 3), "Kill the skiff Skipper (1a2b3c4d), with 3 open ledger tasks?");
        assert_eq!(skipper_question(&fleet, 0), "Kill the work fleet Skipper (1a2b3c4d)?");
    }

    #[test]
    fn new_agent_and_new_type_start_the_persons_command() {
        let rows = TaskTypes(vec![("review".into(), TaskRow { agent: "codex".into(), model: Some("gpt-5".into()) })]);
        let dir = Path::new("/no/such/skiff-agent");
        let line = |agents: &[AgentInfo], o: &New| agent_line(agents, &rows, o, dir).unwrap().words.join(" ");
        // The built-in line: no permission bypass.
        let plain = [agent("claude", "claude"), agent("codex", "codex")];
        assert_eq!(line(&plain, &new(Some("claude"), None)), "claude");
        assert_eq!(line(&plain, &new(None, Some("review"))), "codex -m gpt-5");
        // The person's override, with its flags, on both paths.
        let mine = [agent("claude", "claude --dangerously-skip-permissions"), agent("codex", "codex --yolo")];
        assert_eq!(line(&mine, &new(Some("claude"), None)), "claude --dangerously-skip-permissions");
        assert_eq!(line(&mine, &new(Some("codex"), None)), "codex --yolo");
        assert_eq!(line(&mine, &new(None, Some("review"))), "codex --yolo -m gpt-5");
    }

    #[test]
    fn new_agent_takes_a_model_or_refuses_it() {
        let rows = TaskTypes::default();
        let dir = Path::new("/no/such/skiff-agent");
        let with = |agents: &[AgentInfo], id: &str, m: &str| agent_line(agents, &rows, &New { model: Some(m.into()), ..new(Some(id), None) }, dir).map(|s| s.words.join(" "));
        let agents = [agent("claude", "claude --dangerously-skip-permissions"), agent("gemini", "agy"), agent("opencode", "opencode")];
        assert_eq!(with(&agents, "claude", "opus").unwrap(), "claude --dangerously-skip-permissions --model opus");
        assert_eq!(with(&agents, "gemini", "gemini-3.8-flash-medium").unwrap(), "agy --model gemini-3.8-flash-medium");
        // No model flag: an error, and nothing starts.
        let e = with(&agents, "opencode", "x").unwrap_err().to_string();
        assert!(e.contains("opencode takes its model in its command"), "{e}");
        // A custom agent refuses it too.
        let mut mine = agent("mine", "mine-cli");
        mine.custom = true;
        assert!(with(&[mine], "mine", "x").is_err());
    }

    #[test]
    fn new_type_gives_the_agent_its_instruction_file() {
        let dir = std::env::temp_dir().join(format!("skiff-new-type agent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        for t in ["review", "fast", "ui"] {
            std::fs::write(dir.join(format!("types/{t}.md")), "Review only.").unwrap();
        }
        let row = |agent: &str| TaskRow { agent: agent.into(), model: None };
        let rows = TaskTypes(vec![("review".into(), row("claude")), ("fast".into(), row("gemini")), ("ui".into(), row("opencode")), ("plain".into(), row("gemini"))]);
        let agents = [agent("claude", "claude"), agent("gemini", "agy"), agent("opencode", "opencode")];
        let f = dir.join("types/review.md").display().to_string();
        // The path stays one word: the daemon gets it as one argument.
        assert_eq!(agent_line(&agents, &rows, &new(None, Some("review")), &dir).unwrap().words, ["claude", "--append-system-prompt-file", f.as_str()]);
        let ui = agent_line(&agents, &rows, &new(None, Some("ui")), &dir).unwrap();
        assert_eq!((ui.words, ui.env[0].0.as_str()), (vec!["opencode".to_string()], "OPENCODE_CONFIG_CONTENT"));
        // An agent with no way to take it: an error, and nothing starts. No file: the plain command.
        let e = agent_line(&agents, &rows, &new(None, Some("fast")), &dir).unwrap_err().to_string();
        assert!(e.contains("gemini cannot take an instruction file"), "{e}");
        assert_eq!(agent_line(&agents, &rows, &new(None, Some("plain")), &dir).unwrap().words, ["agy"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_task_type_session_takes_the_first_free_number() {
        assert_eq!(numbered("review", ["spec", "Captain Kraken"]), "review");
        assert_eq!(numbered("review", ["review", "review 3"]), "review 2");
        assert_eq!(numbered("review", ["review", "review 2"]), "review 3");
    }

    #[test]
    fn newlines_become_enter() {
        assert_eq!(super::send::enter_keys(b"a\nb\r\nc\r"), b"a\rb\rc\r");
    }

    fn s(role: &str, state: SessionState, fg: Option<&str>) -> SessionInfo {
        let mut s: SessionInfo = serde_json::from_value(serde_json::json!({
            "id": "abcdef0123", "label": "x", "role": role, "cwd": "/", "command": "claude",
            "args": [], "state": "idle", "cols": 80, "rows": 24, "pid": null, "exit_code": null,
        }))
        .unwrap();
        s.state = state;
        // As skiffd keeps it: a session at work has a turn open.
        s.turn.open = state == SessionState::Working;
        s.foreground_program = fg.map(String::from);
        s
    }

    #[test]
    fn remote_alias_uses_live_project_then_fleet_marks() {
        let mut project = s("agent", SessionState::Idle, None);
        project.skipper = Some("remote-only".into());
        let mut fleet = project.clone();
        fleet.id = "fleet-id".into();
        fleet.skipper = Some(skiff_client::skipper::fleet_scope("remote-only"));
        let mut inventory = [fleet, project];
        let alias = "remote-only Skipper";
        assert_eq!(crate::resolve::remote_session(&inventory, alias).unwrap().id, inventory[1].id);
        inventory[1].exit_code = Some(0);
        assert_eq!(crate::resolve::remote_session(&inventory, alias).unwrap().id, inventory[0].id);
    }

    #[test]
    fn the_state_says_what_the_program_reports() {
        let with = |state, status: serde_json::Value| {
            let mut x = s("agent", state, None);
            x.program_status = serde_json::from_value(status).unwrap();
            super::state_text(&x)
        };
        assert_eq!(super::state_text(&s("agent", SessionState::Idle, None)), "idle");
        assert_eq!(with(SessionState::Waiting, serde_json::json!({"state": "blocked", "kind": "permission"})), "waiting (permission)");
        assert_eq!(with(SessionState::Idle, serde_json::json!({"state": "done"})), "idle (done)");
        assert_eq!(with(SessionState::Idle, serde_json::json!({"state": "error", "ended": true})), "idle (failed)");
        assert_eq!(with(SessionState::Working, serde_json::json!({"state": "working", "progress": 40})), "working 40%");
        assert_eq!(with(SessionState::Working, serde_json::json!({"state": "working", "stalled": true})), "working (no output)");
    }

    fn code(x: &SessionInfo, here: Option<&str>, shell: bool, caller: Option<&str>) -> i32 {
        refusal(x, here, shell, caller).map_or(0, |r| r.0)
    }

    #[test]
    fn order_and_codes() {
        use SessionState::*;
        let idle = s("agent", Idle, Some("claude"));
        assert_eq!(code(&idle, Some("abcdef0123"), true, None), 7);
        assert_eq!(code(&s("agent", Waiting, Some("claude")), Some("abcdef0123"), true, None), 7);
        assert_eq!(code(&s("agent", Waiting, Some("bash")), None, true, None), 3);
        assert_eq!(code(&s("agent", Working, None), None, true, None), 4);
        assert_eq!(code(&s("shell", Done, None), None, true, None), 6);
        assert_eq!(code(&idle, Some("other"), false, None), 0);
    }

    /// #311: Claude Code reports `working` for a shell it left running
    /// after its turn ended. No turn is open, so a send goes in. A prompt
    /// refuses a send whether or not a turn is open.
    #[test]
    fn an_open_turn_refuses_a_send_and_background_work_does_not() {
        use skiff_core::session::{Gate, Refusal};
        use SessionState::*;
        let mut bg = s("agent", Working, Some("claude"));
        bg.turn.open = false;
        assert_eq!(code(&bg, None, false, None), 0);
        let mut turn = s("agent", Idle, Some("claude"));
        turn.turn.open = true;
        assert_eq!(code(&turn, None, false, None), 4);
        let mut asks = s("agent", Waiting, Some("claude"));
        asks.waiting_cause = Some("report".into());
        assert_eq!(asks.refuses(Gate::Ready), Some(Refusal::Waiting { cause: Some("report".into()) }));
        assert_eq!(asks.refuses(Gate::NoPrompt), Some(Refusal::Waiting { cause: Some("report".into()) }));
        assert_eq!(asks.refuses(Gate::None), None);
        // The Enter after a paste goes into a turn the paste's echo opened.
        assert_eq!(turn.refuses(Gate::NoPrompt), None);
        assert_eq!(s("agent", Done, None).refuses(Gate::None), Some(Refusal::Done));
    }

    #[test]
    fn shell_check() {
        use SessionState::Idle;
        // An agent that exited to a shell, and a nested shell, need --shell.
        assert_eq!(code(&s("agent", Idle, Some("bash")), None, false, None), 5);
        assert_eq!(code(&s("agent", Idle, Some("/usr/bin/zsh")), None, false, None), 5);
        assert_eq!(code(&s("agent", Idle, Some("bash")), None, true, None), 0);
        // Unknown program.
        assert_eq!(code(&s("shell", Idle, None), None, false, None), 5);
        assert_eq!(code(&s("shell", Idle, Some("")), None, false, None), 5);
        assert_eq!(code(&s("shell", Idle, None), None, true, None), 0);
        // The caller's SHELL counts as a shell.
        assert_eq!(code(&s("shell", Idle, Some("xonsh")), None, false, Some("/usr/bin/xonsh")), 5);
        assert_eq!(code(&s("shell", Idle, Some("xonsh")), None, false, Some("")), 0);
        // A shell-role pane with an agent in front.
        assert_eq!(code(&s("shell", Idle, Some("codex")), None, false, Some("/bin/bash")), 0);
    }

    fn screen(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    /// A capture in `tests/fixtures/paste`: the screen before the paste,
    /// the screen after it, and the text.
    macro_rules! capture {
        ($name:literal) => {
            (
                screen(&include_str!(concat!("../tests/fixtures/paste/", $name, ".before")).lines().collect::<Vec<_>>()),
                screen(&include_str!(concat!("../tests/fixtures/paste/", $name, ".after")).lines().collect::<Vec<_>>()),
                include_str!(concat!("../tests/fixtures/paste/", $name, ".txt")),
            )
        };
    }

    /// What a paste shows when Claude Code's input box was empty before it.
    fn paste_seen(before: &[String], after: &[String], text: &str) -> Seen {
        send::paste_seen(before, after, text, true)
    }

    fn exact(seen: &Seen) -> Option<bool> {
        match seen {
            Seen::Shown { exact, .. } => Some(*exact),
            Seen::Missed(_) => None,
        }
    }

    #[test]
    fn the_paste_is_confirmed_by_new_rows_with_its_text() {
        let rule = "─".repeat(40);
        let before = screen(&["❯ Reply with ok.", "ok", &rule, "❯", &rule, "  ? for shortcuts"]);
        // The same text again: the input row is new, though the transcript has the text.
        let typed = screen(&["❯ Reply with ok.", "ok", &rule, "❯ Reply  with ok.", &rule]);
        assert_eq!(paste_seen(&before, &typed, "Reply with ok.\n"), Seen::Shown { rows: screen(&["❯ Reply  with ok."]), exact: true });
        let placeholder = screen(&["ok", &rule, "❯ [Pasted text #1 +12 lines]", &rule]);
        assert_eq!(exact(&paste_seen(&before, &placeholder, "line one\nline two")), Some(false));
        // agy's colored hint, and a screen with no change: not confirmed.
        let hint = screen(&["╭──────────────╮", "│ > Auto mode: edits auto-approved │", "╰──────────────╯"]);
        assert_eq!(paste_seen(&hint, &hint, "Reply with ok."), Seen::Missed(Miss::NoChange));
        assert_eq!(paste_seen(&before, &before, "Reply with ok."), Seen::Missed(Miss::NoChange));
    }

    /// OpenCode drew a ~170-character paste as `[Pasted ~1 lines]`, and its
    /// footer dropped the context count and hints at the same time. Its box
    /// has no rules, so both rows were new: the placeholder row alone counts.
    #[test]
    fn an_opencode_placeholder_with_a_changed_footer_is_confirmed() {
        let foot = "╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀";
        let before = screen(&["     Done.", "     ▣  Build · Big Pickle · 3.5s", "  ┃", "  ┃", "  ┃", "  ┃  Build · Big Pickle OpenCode", foot, "   /home/u/scratch       27.4K (14%)  ctrl+p commands"]);
        let after = screen(&["     Done.", "     ▣  Build · Big Pickle · 3.5s", "  ┃", "  ┃  [Pasted ~1 lines]", "  ┃", "  ┃  Build · Big Pickle OpenCode", foot, "   /home/u/scratch"]);
        let text = "a".repeat(170);
        assert_eq!(paste_seen(&before, &after, &text), Seen::Shown { rows: screen(&["  ┃  [Pasted ~1 lines]"]), exact: true });
    }

    /// pi 1.11.0 draws a long paste as `[paste #1 +14 lines]`, and one long
    /// line as `[paste #1 1200 chars]`, between the rules of its editor.
    #[test]
    fn a_pi_placeholder_is_confirmed() {
        let rule = "─".repeat(50);
        let before = screen(&["Done.", &rule, "", &rule, "↑10 ↓5 0.0%/128k (auto)      echo"]);
        let lines: String = (0..14).map(|i| format!("line {i} of a long probe message\n")).collect();
        let after = screen(&["Done.", &rule, "[paste #1 +14 lines]", &rule, "↑10 ↓5 0.0%/128k (auto)      echo"]);
        assert_eq!(paste_seen(&before, &after, &lines), Seen::Shown { rows: screen(&["[paste #1 +14 lines]"]), exact: true });
        let long = "a".repeat(1200);
        let after = screen(&["Done.", &rule, "[paste #1 1200 chars]", &rule, "↑10 ↓5 0.0%/128k (auto)      echo"]);
        assert_eq!(paste_seen(&before, &after, &long), Seen::Shown { rows: screen(&["[paste #1 1200 chars]"]), exact: true });
        // A count that does not fit, and a word that only starts the same.
        let after = screen(&["Done.", &rule, "[paste #1 1199 chars]", &rule, "↑10 ↓5 0.0%/128k (auto)      echo"]);
        assert!(!matches!(paste_seen(&before, &after, &long), Seen::Shown { exact: true, .. }));
        let after = screen(&["Done.", &rule, "[pasteboard 3 lines]", &rule, "↑10 ↓5 0.0%/128k (auto)      echo"]);
        assert!(!matches!(paste_seen(&before, &after, &lines), Seen::Shown { exact: true, .. }));
    }

    /// #300: Claude Code wrapped a short lead-in and a long path, so no one
    /// row held the start of the text. The 658-byte task text and the box of
    /// the pane it stuck in, at 120 columns.
    #[test]
    fn a_paste_wrapped_after_a_short_lead_in_is_confirmed_exactly() {
        let (before, after, text) = capture!("claude-A");
        assert_eq!(text.len(), 658);
        let Seen::Shown { rows, exact } = paste_seen(&before, &after, text) else { panic!("not confirmed") };
        assert!(exact);
        assert_eq!(rows.len(), 8);
        // Claude Code draws a no-break space after its prompt mark.
        assert_eq!(rows[0], "❯\u{a0}Read the rules in");
    }

    /// Captured at 120x40, without the banner and footer. The cursor
    /// moved from (9, 3) to (29, 115) in one-based terminal coordinates.
    #[test]
    fn a_scrolled_paste_with_the_count_inside_the_box() {
        let (before, after, text) = capture!("expanded");
        let check = |screen: &[String]| send::expanded_box(&before, (1, 2), screen, (21, 114), text);
        let rows = check(&after).unwrap();
        assert_eq!(rows.last(), after.get(21));
        assert!(send::expanded_box(&before, (1, 5), &after, (21, 114), text).is_none());
        assert!(send::expanded_box(&before, (1, 2), &after, (20, 114), text).is_none());
        let mut changed = after.clone();
        changed[1] = "> ↑ 1 more line".into();
        assert!(check(&changed).is_none());
        changed[1] = after[1].clone();
        changed[3].push_str(" unrelated");
        assert!(check(&changed).is_none());
    }

    /// Claude Code scrolls its input box in a short pane: the top border
    /// counts the rows above, and the start of the text is not on the screen.
    /// A 671-character line in a pane of 113x20. The capture is without its
    /// first 4 rows, the start banner. No other text of it is edited.
    #[test]
    fn a_paste_in_a_scrolled_box_is_confirmed_by_its_end() {
        let (before, after, text) = capture!("claude-scrolled");
        assert_eq!(text.chars().count(), 671);
        assert!(after.iter().any(|r| r.starts_with("─── ↑ 3 more ─")));
        let Seen::Shown { rows, exact } = paste_seen(&before, &after, text) else { panic!("not confirmed") };
        // Three rows of the box are hidden: Skiff cannot say it holds only the text.
        assert!(!exact);
        // The Enter step gets the visible rows, and sees them leave.
        assert_eq!(rows.len(), 5);
        assert!(rows[0].starts_with("  /home/u/demo/harbor-tools/shared/"));
        assert!(paste_left(&after, &before, &rows));
        assert!(!paste_left(&after, &after, &rows));
        // A session with a name has it in the same border.
        let named: Vec<String> = after.iter().map(|r| if r.contains('↑') { format!("{} demo name ─", r.chars().take(101).collect::<String>()) } else { r.clone() }).collect();
        assert!(matches!(paste_seen(&before, &named, text), Seen::Shown { exact: false, .. }));
    }

    /// A scrolled box confirms a paste only by new rows that are the end of
    /// the text, below a border that counts enough hidden rows for the rest.
    #[test]
    fn a_scrolled_box_that_does_not_show_the_end_of_the_paste_is_not_confirmed() {
        let (before, after, text) = capture!("claude-scrolled");
        let changed = Seen::Missed(Miss::BoxChanged);
        let edit = |from: &str, to: &str| -> Vec<String> {
            assert!(after.iter().any(|r| r.contains(from)), "{from}");
            after.iter().map(|r| r.replace(from, to)).collect()
        };
        // The end was on the screen before the paste: unchanged, or the box
        // scrolled for other text.
        assert_eq!(paste_seen(&after, &after, text), Seen::Missed(Miss::NoChange));
        assert_eq!(paste_seen(&after, &edit("↑ 3 more", "↑ 5 more"), text), changed);
        // The same, after a resize wrapped the text at another column.
        let resized: Vec<String> = after.iter().filter(|r| !r.contains("/shared/styles/")).map(|r| r.replace("↑ 3 more", "↑ 4 more")).collect();
        assert_eq!(paste_seen(&after, &resized, text), changed);
        // The border is not new: the box had scrolled as far for other text.
        let drafted = edit("/result.md.", "/draft.md.");
        assert_eq!(paste_seen(&drafted, &after, text), changed);
        // Cut at its end, and a part missing from the visible rows.
        assert_eq!(paste_seen(&before, &edit("/result.md.", "/resu"), text), changed);
        assert_eq!(paste_seen(&before, &edit("scratch copies ", ""), text), changed);
        // The start is missing: the hidden row has no room for the rest.
        assert_eq!(paste_seen(&before, &edit("↑ 3 more", "↑ 1 more"), text), changed);
        // Nothing shows that the box scrolled, so the start can be missing.
        assert_eq!(paste_seen(&before, &edit(" ↑ 3 more ", "──────────"), text), changed);
        // The bottom border is not on the screen: there can be more rows.
        let bottom = after.iter().rposition(|r| r.starts_with('─')).unwrap();
        assert_eq!(paste_seen(&before, &after[..bottom], text), changed);
        // A short end that other texts have too: alone, and with the whole
        // end new higher on the screen.
        let rule = "─".repeat(100);
        let short = screen(&[&format!("─── ↑ 2 more {rule}"), "  Write your result to result.md.", &rule]);
        let long = format!("{} Write your result to result.md.", "Draw one line for each day. ".repeat(5));
        assert_eq!(paste_seen(&before, &short, &long), changed);
        let mut above = screen(&["each day. Draw one line for each day. Draw one line for each day. Write your result to result.md."]);
        above.extend(short);
        assert_eq!(paste_seen(&before, &above, &long), changed);
    }

    /// The same text in a pane of 40x24, where the count and the session's
    /// name take most of the top border.
    #[test]
    fn a_paste_in_a_scrolled_box_of_a_narrow_pane_is_confirmed() {
        let text = include_str!("../tests/fixtures/paste/claude-scrolled.txt");
        let lines = |s: &str| screen(&s.lines().collect::<Vec<_>>());
        let before = lines(include_str!("../tests/fixtures/paste/claude-scrolled-narrow.before"));
        let after = lines(include_str!("../tests/fixtures/paste/claude-scrolled-narrow.after"));
        let top = after.iter().find(|r| r.contains('↑')).unwrap();
        assert_eq!(top, "─── ↑ 14 more ────────────── demo name ─");
        let seen = paste_seen(&before, &after, text);
        assert!(matches!(&seen, Seen::Shown { rows, exact: false } if rows.len() == 7), "{seen:?}");
        let unnamed: Vec<String> = after.iter().map(|r| r.replace(" demo name ", "───────────")).collect();
        assert!(matches!(paste_seen(&before, &unnamed, text), Seen::Shown { exact: false, .. }));
    }

    /// #366: only the last box on the screen confirms a scrolled paste.
    /// Output that looks like its border does not confirm one, and does not
    /// hide a real one.
    #[test]
    fn only_the_input_box_itself_confirms_a_scrolled_paste() {
        let changed = Seen::Missed(Miss::BoxChanged);
        let rule = "─".repeat(80);
        let top = format!("─── ↑ 3 more {}", "─".repeat(67));
        let tail = "B".repeat(64);
        let text = format!("{}{tail}", "A".repeat(64));
        let before = screen(&[&rule, "❯", &rule, "  ? for shortcuts"]);
        let row = format!("  {tail}");
        let confirmed = Seen::Shown { rows: screen(&[&row]), exact: false };
        let real = [top.as_str(), &row, &rule, "  ? for shortcuts"];
        assert_eq!(paste_seen(&before, &screen(&real), &text), confirmed);
        // Output above the real box, which did not take the text: rows that
        // only start as borders do, and a whole box.
        let loose = ["─ ↑ +1 more ordinary tool output", &tail, "─ extra content, not a bottom border"];
        for fake in [loose, [&top, &row, &rule]] {
            let mut all = screen(&fake);
            all.extend(screen(&[&rule, "❯ old draft", &rule]));
            assert_eq!(paste_seen(&before, &all, &text), changed);
        }
        // Two matching borders: the real box is the lower one.
        let mut two = screen(&[&top, "  other output"]);
        two.extend(screen(&real));
        assert_eq!(paste_seen(&before, &two, &text), confirmed);
        // A border below the box does not stand in for it.
        for below in ["─ ↑ 999 more later status", &top] {
            let mut all = screen(&real);
            all.push(below.to_string());
            assert_eq!(paste_seen(&before, &all, &text), confirmed, "{below}");
        }
        // A row of the text that starts with `─` is no bottom border, and one
        // that is missing at the end is missed.
        let ruled = format!("{text}\n{}", "─".repeat(70));
        assert_eq!(paste_seen(&before, &screen(&real), &ruled), changed);
        let line = format!("  {}", "─".repeat(70));
        let whole = screen(&[&top, &row, &line, &rule]);
        assert!(matches!(paste_seen(&before, &whole, &ruled), Seen::Shown { .. }));
        assert_eq!(paste_seen(&before, &screen(&[&top, &row, &line, "  more", &rule]), &text), changed);
        // Rows are hidden below too, so the end does not show.
        let bottom = top.replace('↑', "↓");
        assert_eq!(paste_seen(&before, &screen(&[&top, &row, &bottom]), &text), changed);
    }

    /// #366: the hidden rows of a scrolled box can show a draft in front of
    /// the text, so the box must be empty before the paste. Claude Code's dim
    /// suggestion is no draft.
    #[test]
    fn a_scrolled_box_that_held_text_before_the_paste_is_not_confirmed() {
        let claude = s("agent", SessionState::Idle, Some("claude"));
        // The rows of real screens: 40 columns, in a session with a name.
        let at = |mark: &str, input: &str| format!("\x1bc● Done.\r\n\x1b[38;2;136;136;136m{} demo name ─\x1b[0m\r\n{mark}\u{a0}{input}\x1b[0m\r\n{}\r\n  ? for shortcuts", "─".repeat(28), "─".repeat(40));
        let empty = |s: &SessionInfo, screen: &str| empty_box(s, screen.as_bytes(), 40, 8);
        let suggestion = "\x1b[0;2mTry \"create a util logging.py that…\"";
        assert!(empty(&claude, &at("❯", "")));
        assert!(empty(&claude, &at("❯", suggestion)));
        // What an earlier send left: no key of the person, so no draft flag.
        assert!(!empty(&claude, &at("❯", "old draft")));
        assert!(!empty(&claude, &at("❯", "[Pasted text #1 +12 lines]")));
        assert!(!empty(&claude, &at("!", suggestion)));
        assert!(!empty(&claude, "\x1bc● Done."));
        // The person's keys, and another agent.
        assert!(!empty(&SessionInfo { draft: true, ..claude.clone() }, &at("❯", "")));
        let plain = at("❯", "").replace(" demo name ─", &"─".repeat(12));
        assert!(empty(&claude, &plain));
        assert!(!empty(&s("agent", SessionState::Idle, Some("grok")), &plain));
        // The same screens confirm the paste only after an empty box.
        let (before, after, text) = capture!("claude-scrolled");
        assert!(matches!(send::paste_seen(&before, &after, text, true), Seen::Shown { .. }));
        assert_eq!(send::paste_seen(&before, &after, text, false), Seen::Missed(Miss::BoxChanged));
    }

    /// Each Claude Code capture of the repro (#300) is confirmed, and the box
    /// holds exactly the text: word wraps inside the start (B, L), a narrow
    /// pane (J), a long word cut in place (B0, E, I), one short row (F), a
    /// newline (G) and a placeholder whose line count fits (H).
    #[test]
    fn each_captured_claude_paste_is_confirmed_exactly() {
        let all = [
            ("B", capture!("claude-B")),
            ("B0", capture!("claude-B0")),
            ("C", capture!("claude-C")),
            ("D", capture!("claude-D")),
            ("E", capture!("claude-E")),
            ("F", capture!("claude-F")),
            ("G", capture!("claude-G")),
            ("H", capture!("claude-H")),
            ("I", capture!("claude-I")),
            ("J", capture!("claude-J")),
            ("K", capture!("claude-K")),
            ("L", capture!("claude-L")),
            ("M", capture!("claude-M")),
        ];
        for (name, (before, after, text)) in all {
            assert_eq!(exact(&paste_seen(&before, &after, text)), Some(true), "case {name}");
        }
    }

    #[test]
    fn a_paste_is_confirmed_by_its_text_anywhere_and_is_not_exact_beside_other_text() {
        let (empty, after, text) = capture!("claude-B");
        let (_, placeholder, _) = capture!("claude-H");
        let rule = "─".repeat(120);
        let at_box = |rows: &[&str]| {
            let mut s = screen(&["", &rule]);
            s.extend(screen(rows));
            s.extend(screen(&[&rule, "  ⏵⏵ bypass permissions on (shift+tab to cycle)"]));
            s
        };
        let path = "/Users/alice/skiff-agent/projects/sample-portal/results/a1234567-build-the-wiki/b1234567-build-wiki-and-docs-branch";
        // A placeholder whose line count does not fit: confirmed, not exact.
        assert_eq!(exact(&paste_seen(&empty, &placeholder, "Line one of two.\nLine two of two.")), Some(false));
        // The text higher on the screen, the box empty: the program took the
        // paste and drew it there. Skiff knows no box, so this is confirmed.
        // The Enter that follows goes to an empty box, and the turn check decides.
        let mut transcript = screen(&[&format!("❯ {}", text.trim())]);
        transcript.extend(empty.clone());
        assert!(matches!(paste_seen(&empty, &transcript, text), Seen::Shown { .. }));
        // A person's draft, then the text: confirmed by its start, not exact.
        let draft = at_box(&["❯ my draft"]);
        let both = at_box(&["❯ my draft Say ok then stop", &format!("  {path}"), "  and say no more."]);
        assert_eq!(exact(&paste_seen(&draft, &both, text)), Some(false));
        // The text twice, also when the box held it once already.
        let twice = at_box(&["❯ Say ok then stop", &format!("  {path}"), "  and say no more.Say ok then stop", &format!("  {path}"), "  and say no more."]);
        assert_eq!(exact(&paste_seen(&empty, &twice, text)), Some(false));
        assert_eq!(exact(&paste_seen(&after, &twice, text)), Some(false));
        // A box that already held the text, unchanged: not new.
        assert_eq!(paste_seen(&after, &after, text), Seen::Missed(Miss::NoChange));
        // A dim suggestion in the box, before and after.
        let hint = at_box(&["❯ Try \"refactor send.rs\""]);
        assert_eq!(paste_seen(&hint, &hint, text), Seen::Missed(Miss::NoChange));
        // Other text in the box: it changed, without the text.
        assert_eq!(paste_seen(&empty, &at_box(&["❯ Say ok"]), text), Seen::Missed(Miss::BoxChanged));
    }

    /// One wrapped capture each from Codex and OpenCode (a placeholder, with
    /// no box Skiff knows), and agy's bordered box.
    #[test]
    fn other_agents_show_a_wrapped_paste_their_own_way() {
        let (before, after, text) = capture!("codex");
        assert_eq!(exact(&paste_seen(&before, &after, text)), Some(true));
        let (before, after, text) = capture!("opencode");
        assert_eq!(exact(&paste_seen(&before, &after, text)), Some(true));
        let edge = |l: char, r: char| format!("{l}{}{r}", "─".repeat(78));
        let row = |t: &str| format!("│ {t:<77}│");
        let agy = |rows: &[&str]| {
            let mut s = screen(&["", &edge('╭', '╮')]);
            s.extend(rows.iter().map(|t| row(t)));
            s.push(edge('╰', '╯'));
            s
        };
        let before = agy(&["> "]);
        let after = agy(&["> Do the task in", "  /Users/alice/skiff-agent/projects/sample-portal/results/a1234567-build-the-", "  wiki/brief-build.md."]);
        let text = "Do the task in /Users/alice/skiff-agent/projects/sample-portal/results/a1234567-build-the-wiki/brief-build.md.";
        assert_eq!(exact(&paste_seen(&before, &after, text)), Some(true));
    }

    #[test]
    fn enter_is_confirmed_when_the_pasted_row_leaves() {
        let rule = "─".repeat(40);
        let after = screen(&["ok", &rule, "❯ Reply with ok.", &rule]);
        let pasted = screen(&["❯ Reply with ok."]);
        assert!(paste_left(&after, &screen(&["ok", "", &rule, "❯", &rule]), &pasted));
        assert!(!paste_left(&after, &after, &pasted));
    }

    #[test]
    fn unblock_ends_only_a_wait_that_a_send_set() {
        use SessionState::{Idle, Waiting};
        let waiting = |cause: Option<&str>| SessionInfo { waiting_cause: cause.map(String::from), ..s("agent", Waiting, Some("claude")) };
        for cause in ["send not confirmed: paste (the input box changed)", "send not confirmed: paste (nothing showed)", "send not confirmed: enter", "send not confirmed: paste"] {
            assert_eq!(unblock_refusal(&waiting(Some(cause))), None, "{cause}");
        }
        for cause in [Some("prompt"), Some("bell"), Some("title"), Some("report"), None] {
            let (code, msg) = unblock_refusal(&waiting(cause)).expect("refused");
            assert_eq!(code, 3, "{cause:?}");
            assert!(msg.contains("Nothing changed"), "{msg}");
        }
        assert_eq!(unblock_refusal(&s("agent", Idle, Some("claude"))).map(|r| r.0), Some(0));
        // The exit 3 of send and wait names unblock only for a send's wait.
        assert!(super::waiting_msg("x", "abcdef0123", Some("send not confirmed: paste (nothing showed)")).contains("skiff unblock abcdef01"));
        assert!(!super::waiting_msg("x", "abcdef0123", Some("prompt")).contains("unblock"));
    }

    /// `interrupt` presses its key only into a working known agent that is
    /// not the caller and waits for no one: a prompt is the person's.
    #[test]
    fn interrupt_presses_a_key_only_into_a_working_known_agent() {
        use super::interrupt::{key, refusal, CAUSE};
        use SessionState::{Done, Idle, Waiting, Working};
        assert_eq!(key("claude"), b"\x1b");
        assert_eq!(key("grok"), b"\x03", "grok ignores Esc while it works");
        assert_eq!(key("hermes"), b"\x03", "hermes ignores Esc mid-turn");
        assert!(CAUSE.starts_with(skiff_core::protocol::SEND_NOT_CONFIRMED), "skiff unblock ends it");
        assert_eq!(refusal(&s("agent", Working, Some("claude")), None), None);
        assert_eq!(refusal(&s("agent", Working, Some("codex")), Some("other")), None);
        let code = |x: SessionInfo, here: Option<&str>| refusal(&x, here).map(|r| r.0);
        assert_eq!(code(s("agent", Working, Some("claude")), Some("abcdef0123")), Some(7));
        assert_eq!(code(s("agent", Waiting, Some("claude")), None), Some(3));
        assert_eq!(code(s("agent", Done, Some("claude")), None), Some(6));
        assert_eq!(code(s("shell", Working, Some("bash")), None), Some(5));
        assert_eq!(code(s("agent", Working, Some("sh")), None), Some(5));
        assert_eq!(code(s("agent", Idle, Some("claude")), None), Some(2));
    }

    /// `--replace` reads the send's refusal before it stops a turn: a pane
    /// the send would refuse once idle is never stopped. Its open turn alone
    /// does not refuse, since the stop ends it.
    #[test]
    fn replace_reads_the_send_refusal_before_the_stop() {
        use SessionState::{Waiting, Working};
        let code = |x: SessionInfo, shell: bool| super::refusal_after_stop(&x, shell).map(|r| r.0);
        assert_eq!(code(s("agent", Working, Some("claude")), false), None);
        assert_eq!(code(s("agent", Working, Some("bash")), false), Some(5));
        assert_eq!(code(s("agent", Working, Some("bash")), true), None);
        assert_eq!(code(s("agent", Waiting, Some("claude")), false), Some(3));
    }

    /// A skiffd older than `unblock` answers it as it answers any request it
    /// cannot read: "bad request: unknown variant …". Its protocol is the same.
    #[test]
    fn an_older_skiffd_refuses_unblock_and_the_cli_says_to_reload() {
        let line = serde_json::to_string(&skiff_core::protocol::Request::Unblock { session: "abc".into() }).unwrap();
        assert_eq!(line, r#"{"cmd":"unblock","session":"abc"}"#);
        let unknown = serde_json::from_str::<skiff_core::protocol::Request>(&line.replace("unblock", "no_such_request")).unwrap_err();
        let (code, msg) = unblock_failed("x (abc)", &format!("bad request: {unknown}"));
        assert_eq!(code, 1);
        assert!(msg.contains("skiff daemon reload"), "{msg}");
        assert_eq!(unblock_failed("x (abc)", "session abc waits for the person: prompt. A person answers it in the pane").0, 3);
        assert_eq!(unblock_failed("x (abc)", "no such session: abc").0, 1);
    }

    #[test]
    fn known_agents_only() {
        use SessionState::Idle;
        for fg in ["claude", "codex", "gemini", "grok", "opencode", "hermes", "kimi", "pi"] {
            assert!(super::is_agent(&s("shell", Idle, Some(fg))), "{fg}");
        }
        for fg in [None, Some("bash"), Some("sh"), Some("vim"), Some("node")] {
            assert!(!super::is_agent(&s("agent", Idle, fg)), "{fg:?}");
        }
    }
}

#[cfg(test)]
mod task_doc_tests {
    use super::task_doc;

    /// The report names only the row this call inserted. With no insert it
    /// names no task, whatever rows the pane has: the lookup never runs.
    #[test]
    fn the_report_names_only_the_inserted_row() {
        assert!(task_doc(None, |_| panic!("no lookup without an insert")).is_null());
        let i = crate::ledger::Inserted { uid: "aa000001".into(), pane: Some("p1".into()), generation: Some(3) };
        let doc = task_doc(Some(&i), |uid| (uid == "aa000001").then(|| "pending".to_owned()));
        assert_eq!(doc["uid"], "aa000001");
        assert_eq!(doc["state"], "pending");
        // The pane and generation as the insert wrote them.
        assert_eq!((doc["pane"].as_str(), doc["generation"].as_i64()), (Some("p1"), Some(3)));
        // A state that cannot be read keeps the uid.
        let j = crate::ledger::Inserted { uid: "aa000002".into(), pane: None, generation: None };
        assert_eq!(task_doc(Some(&j), |_| None)["uid"], "aa000002");
    }
}

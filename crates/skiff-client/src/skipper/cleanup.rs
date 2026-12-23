//! Settings › Skippers' cleanup (#307): each project and fleet Skipper with
//! a setup, when it was last used, and Remove, which takes the setup away and
//! never a result, a ledger row or a project. The app runs this for its own
//! computer, and `skiff-host` runs it for a remote Host (`skipper_cleanup@1`).
//!
//! A setup is the Skipper's instruction file in its folder in the agent
//! folder (`projects/<name>/SKIPPER.md`, `fleets/<name>/SKIPPER.md`, with
//! the `.bak` that Reset… leaves), its face (`avatar.toml` there), its line
//! in the agent folder's marker, and its `[skiff_agent.skippers]` row and
//! `skippers_order` place in `projects.toml`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use skiff_core::{
    config::{self, Config},
    session::{SessionInfo, SessionState},
};
use skiff_host_api::{HostSkipperRow, SkipperRemoved};

use super::folder::{folder, hash, lock, record, written};
use super::identity::FLEET;
use super::project::SKIPPER_FILE;

/// The face of a Skipper, in its folder. The app writes it.
pub const AVATAR_FILE: &str = "avatar.toml";

/// Why a Remove refused one scope. The page words them.
pub const RUNNING: &str = "running";
pub const OPEN_WORK: &str = "open_work";
pub const NO_SESSIONS: &str = "no_sessions";
pub const NO_LEDGER: &str = "no_ledger";

/// A project's or fleet's name that can name a folder in the agent folder:
/// no `/`, `\` or NUL, not empty, `.` or `..`.
fn valid(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// The folder in the agent folder `top` that a scope names, and the path of
/// its instruction file there. Refused for a name that would leave it.
fn place(top: &Path, scope: &str) -> Result<(PathBuf, String)> {
    let (kind, name) = match scope.strip_prefix(FLEET) {
        Some(f) => ("fleets", f),
        None => ("projects", scope),
    };
    if !valid(name) {
        bail!("the name {name:?} cannot name a Skipper folder");
    }
    Ok((top.join(kind).join(name), format!("{kind}/{name}/{SKIPPER_FILE}")))
}

/// `path` is a real folder, not a link to one. A missing one is not.
fn real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Each scope Skiff knows on this Host, with the state of its project:
/// every project, open or closed, each fleet of them, and each folder in
/// `projects/` and `fleets/` whose name is in neither.
fn scopes(cfg: &Config, top: &Path) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = Vec::new();
    let mut fleets: Vec<(&str, bool)> = Vec::new();
    for p in &cfg.projects {
        if let Some(f) = p.fleet.as_deref() {
            match fleets.iter_mut().find(|(n, _)| *n == f) {
                Some((_, open)) => *open |= !p.closed,
                None => fleets.push((f, !p.closed)),
            }
        }
    }
    for (f, open) in &fleets {
        out.push((format!("{FLEET}{f}"), if *open { "open" } else { "closed" }));
    }
    for p in &cfg.projects {
        out.push((p.name.clone(), if p.closed { "closed" } else { "open" }));
    }
    let known: HashSet<String> = out.iter().map(|(s, _)| s.clone()).collect();
    for (kind, prefix) in [("fleets", FLEET), ("projects", "")] {
        let Ok(list) = std::fs::read_dir(top.join(kind)) else { continue };
        let mut names: Vec<String> = list
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| valid(n))
            .map(|n| format!("{prefix}{n}"))
            .filter(|s| !known.contains(s))
            .collect();
        names.sort();
        out.extend(names.into_iter().map(|s| (s, "gone")));
    }
    out
}

/// The paths in the agent folder of the Skipper folders whose project or
/// fleet is not in `cfg`: `projects/<name>` and `fleets/<name>`, for Disk
/// use's tree. A folder that is a link is not one.
pub fn gone_folders(cfg: &Config) -> Vec<String> {
    let Ok(top) = folder(cfg) else { return Vec::new() };
    scopes(cfg, &top)
        .into_iter()
        .filter(|(_, state)| *state == "gone")
        .map(|(scope, _)| match scope.strip_prefix(FLEET) {
            Some(f) => format!("fleets/{f}"),
            None => format!("projects/{scope}"),
        })
        .collect()
}

/// The state of the instruction file `rel` in `top`: `none`, `template`
/// (the bytes Skiff last wrote, by the marker) or `edited`.
fn status(top: &Path, rel: &str, marks: &HashMap<String, String>) -> &'static str {
    let path = top.join(rel);
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return "none";
    }
    match (std::fs::read(&path), marks.get(rel)) {
        (Ok(bytes), Some(h)) if &hash(&bytes) == h => "template",
        _ => "edited",
    }
}

/// A session of the Skipper of `scope` that has not ended.
fn runs(sessions: &[SessionInfo], scope: &str) -> bool {
    sessions.iter().any(|s| s.skipper.as_deref() == Some(scope) && s.state != SessionState::Done)
}

/// `2026-10-30T15:00:00Z` (or with a fraction or an offset ignored) in Unix ms.
fn unix_ms(t: &str) -> Option<u64> {
    let n = |a: usize, b: usize| t.get(a..b)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    // Days from 1970-01-01 to the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(((days * 86_400 + hh * 3_600 + mm * 60 + ss) * 1_000).max(0)).ok()
}

/// What the ledger says of each Skipper folder in `dirs`: the newest change
/// of its rows, and whether its work is open. A row is the Skipper's when
/// it owns it (`owner` is its scope) or when its work folder is in the
/// Skipper's folder, as a hand-off to it is.
struct Work {
    newest: HashMap<String, u64>,
    open: HashSet<String>,
}

fn work(rows: &[crate::ledger::Row], dirs: &[(String, PathBuf)]) -> Work {
    let head = crate::ledger::heads(rows);
    let by_uid: HashMap<&str, &crate::ledger::Row> = rows.iter().map(|r| (r.uid.as_str(), r)).collect();
    let mut out = Work { newest: HashMap::new(), open: HashSet::new() };
    for r in rows {
        let wd = r.work_dir.as_deref().map(Path::new);
        for (scope, dir) in dirs {
            if r.owner != *scope && !wd.is_some_and(|w| w.starts_with(dir)) {
                continue;
            }
            if let Some(at) = unix_ms(&r.updated_at) {
                let e = out.newest.entry(scope.clone()).or_insert(0);
                *e = (*e).max(at);
            }
            let closed = by_uid.get(head[&r.uid].as_str()).is_some_and(|h| h.closed_at.is_some());
            if !closed {
                out.open.insert(scope.clone());
            }
        }
    }
    out
}

/// The ledger's rows, or none when there is no ledger yet. `Err`: a ledger
/// that is there and cannot be read.
fn ledger_rows() -> Result<Vec<crate::ledger::Row>> {
    let file = crate::ledger::path()?;
    if !file.exists() {
        return Ok(Vec::new());
    }
    let db = crate::ledger::open_read(&file)?;
    crate::ledger::rows(&db, "", None)
}

/// The newest session of each Skipper in skiffd's session log, by scope, in
/// Unix ms: its end, else its start. Read-only; none when there is no log.
fn log_newest() -> HashMap<String, u64> {
    use rusqlite::{Connection, OpenFlags};
    let file = skiff_core::state::session_log_path();
    let read = || -> rusqlite::Result<HashMap<String, u64>> {
        let db = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        db.busy_timeout(std::time::Duration::from_secs(2))?;
        let mut st = db.prepare("SELECT actor, max(max(started_at, coalesce(ended_at, 0))) FROM sessions WHERE actor LIKE 'skipper:%' GROUP BY actor")?;
        let it = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(it.flatten().filter_map(|(a, at)| Some((a.strip_prefix("skipper:")?.to_string(), u64::try_from(at).ok()?))).collect())
    };
    if !file.is_file() {
        return HashMap::new();
    }
    read().unwrap_or_default()
}

/// The newest change of a Skipper's own files, in Unix ms: its instruction
/// file, and each entry directly in its `results/` (never deeper, never
/// through a link). The fallback of Last used when neither the ledger nor the
/// session log has a date: it is never earlier than the true last use.
fn files_newest(file: &Path, dir: &Path) -> Option<u64> {
    let ms = |m: std::fs::Metadata| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64);
    // A Skipper folder that is a link is not the Skipper's: no date from it, as Remove takes nothing from it.
    if !real_dir(dir) {
        return None;
    }
    let own = std::fs::symlink_metadata(file).ok().filter(|m| m.is_file()).and_then(ms);
    let results = dir.join("results");
    let entries = real_dir(&results)
        .then(|| std::fs::read_dir(&results).ok())
        .flatten()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.path().symlink_metadata().ok().and_then(ms));
    own.into_iter().chain(entries).max()
}

/// Each project and fleet Skipper with a setup: an instruction file, or its
/// own `[skiff_agent.skippers]` row. `sessions`: the Host's sessions, for
/// running; without them no row runs. Reads once; changes nothing.
pub fn rows(cfg: &Config, sessions: Option<&[SessionInfo]>) -> Result<Vec<HostSkipperRow>> {
    let top = folder(cfg)?;
    let marks: HashMap<String, String> = written(&top).into_iter().collect();
    let mut found: Vec<(String, &'static str, PathBuf, String)> = Vec::new();
    for (scope, project) in scopes(cfg, &top) {
        let Ok((dir, file)) = place(&top, &scope) else { continue };
        found.push((scope, project, dir, file));
    }
    let dirs: Vec<(String, PathBuf)> = found.iter().map(|(s, _, d, _)| (s.clone(), d.clone())).collect();
    // A ledger that cannot be read leaves the dates and the open work out.
    let ledger = ledger_rows().unwrap_or_default();
    let work = work(&ledger, &dirs);
    let log = log_newest();
    let none: &[SessionInfo] = &[];
    let live = sessions.unwrap_or(none);
    Ok(found
        .into_iter()
        .filter_map(|(scope, project, dir, file)| {
            let status = status(&top, &file, &marks);
            let running = runs(live, &scope);
            if status == "none" && !cfg.skiff_agent.skippers.contains_key(&scope) && !running {
                return None;
            }
            // The ledger and the session log; only when both have none, the Skipper's own files.
            let last_used = [work.newest.get(&scope), log.get(&scope)].into_iter().flatten().copied().max().or_else(|| files_newest(&top.join(&file), &dir));
            Some(HostSkipperRow { open_work: work.open.contains(&scope), scope, project: project.into(), status: status.into(), file, running, last_used })
        })
        .collect())
}

/// Removes one path that is a file or a link, never what a link names and
/// never a folder. A missing path is already gone.
fn remove_file(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(m) if m.is_dir() => bail!("{} is a folder", path.display()),
        Ok(_) => Ok(std::fs::remove_file(path)?),
    }
}

/// Removes the empty folder `path`. A folder that holds anything, a link
/// and a missing path all stay as they are.
fn remove_empty(path: &Path) {
    if real_dir(path) {
        let _ = std::fs::remove_dir(path);
    }
}

/// Removes the files of one scope's setup. The caller holds [`lock`] and
/// checked it. Only the named files, each a file or a link, never what a
/// link names; then `results/` and the Skipper's folder, each only when
/// empty. A result stays, and so does its folder.
fn remove_files(top: &Path, scope: &str) -> Result<()> {
    let (dir, file) = place(top, scope)?;
    let parent = dir.parent().unwrap_or(top);
    // A link in the way, at the kind's folder or at the Skipper's, leaves the agent folder: nothing goes.
    if std::fs::symlink_metadata(parent).is_ok_and(|m| !m.is_dir()) || std::fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir()) {
        bail!("{} is not a folder", dir.display());
    }
    if !real_dir(&dir) {
        return Ok(());
    }
    let skipper = top.join(&file);
    remove_file(&skipper)?;
    remove_file(&skipper.with_file_name(format!("{SKIPPER_FILE}.bak")))?;
    remove_file(&dir.join(AVATAR_FILE))?;
    record(top, &file, None)?;
    remove_empty(&dir.join("results"));
    remove_empty(&dir);
    Ok(())
}

/// The checks and the removes of [`remove`], with what it read under the
/// lock passed in: the sessions, the ledger's rows, and `drop_row`, which
/// takes a scope's agent row and order place out of the config.
fn remove_in(
    top: &Path,
    scopes: &[String],
    sessions: Option<&[SessionInfo]>,
    ledger: Option<&[crate::ledger::Row]>,
    mut drop_row: impl FnMut(&str) -> Result<()>,
) -> Vec<SkipperRemoved> {
    let mut seen = HashSet::new();
    let list: Vec<&String> = scopes.iter().filter(|s| seen.insert(s.as_str())).collect();
    let dirs: Vec<(String, PathBuf)> = list.iter().filter_map(|s| place(top, s).ok().map(|(d, _)| ((*s).clone(), d))).collect();
    let open = ledger.map(|rows| work(rows, &dirs).open);
    list.into_iter()
        .map(|scope| {
            let error = match (sessions, &open) {
                _ if place(top, scope).is_err() => Some(format!("the name {scope:?} cannot name a Skipper folder")),
                (None, _) => Some(NO_SESSIONS.to_string()),
                (_, None) => Some(NO_LEDGER.to_string()),
                (Some(s), _) if runs(s, scope) => Some(RUNNING.to_string()),
                (_, Some(o)) if o.contains(scope.as_str()) => Some(OPEN_WORK.to_string()),
                _ => remove_files(top, scope).and_then(|()| drop_row(scope)).err().map(|e| format!("{e:#}")),
            };
            SkipperRemoved { scope: scope.clone(), error }
        })
        .collect()
}

/// Removes the setup of each Skipper in `scopes`, checked again under the
/// folder lock at that moment: `live` gives the Host's sessions then, and
/// the ledger is read then. A Skipper that runs, or that has open work, is
/// refused, and the rest go on. Without the sessions or a readable ledger,
/// every scope is refused. One entry for each scope, in order.
pub fn remove(cfg: &Config, scopes: &[String], live: impl FnOnce() -> Option<Vec<SessionInfo>>) -> Result<Vec<SkipperRemoved>> {
    let top = folder(cfg)?;
    let _lock = lock()?;
    let sessions = live();
    let ledger = ledger_rows().ok();
    let rows = config::load()?.skiff_agent;
    let mut order = rows.skippers_order.clone();
    let before = order.len();
    let out = remove_in(&top, scopes, sessions.as_deref(), ledger.as_deref(), |scope| {
        if rows.skippers.contains_key(scope) {
            config::set_skipper_agent(scope, None, None)?;
        }
        order.retain(|s| s != scope);
        Ok(())
    });
    if order.len() != before {
        config::set_skiff_agent(config::SkiffAgentKey::SkippersOrder(&order))?;
    }
    Ok(out)
}

/// Add Skipper…: gives the Skipper of an open project or fleet, which has no
/// setup yet, its own `[skiff_agent.skippers]` row with the agent and model
/// every Skipper takes, so its face, agent and model can be set before its
/// first start.
pub fn add(cfg: &Config, scope: &str) -> Result<()> {
    let top = folder(cfg)?;
    let (_, file) = place(&top, scope)?;
    let open = match scope.strip_prefix(FLEET) {
        Some(f) => super::project::is_fleet(cfg, f),
        None => cfg.projects.iter().any(|p| p.name == scope && !p.closed),
    };
    if !open {
        bail!("{scope} is not an open project or fleet on this Host");
    }
    if cfg.skiff_agent.skippers.contains_key(scope) || std::fs::symlink_metadata(top.join(&file)).is_ok() {
        bail!("The {scope} Skipper has a setup already");
    }
    let agents = skiff_core::project::agents();
    let Some((agent, model)) = super::project::shared_agent(cfg, &agents) else {
        bail!("There is no agent on. Turn one on in Settings › Agents.");
    };
    config::set_skipper_agent(scope, Some(&agent.id), model.as_deref())
}

#[cfg(test)]
mod tests;

//! status, agents, projects.

use std::path::Path;

use anyhow::Result;
use skiff_client::Client;
use skiff_core::{project::ProjectKind, session::SessionInfo};

use crate::{print, resolve};

/// The exit code of `skiff status` when something is stuck: the watcher
/// does not run while a Skipper does, the person was told of a notice, or a
/// notice is held for more than a minute.
pub const STUCK: i32 = 3;
/// A Skipper that runs this long with no watcher has none coming: skiffd
/// starts one within seconds.
const NO_WATCHER_MS: u64 = 30_000;

/// Prints the status. The exit code: 0, or [`STUCK`].
pub async fn status(socket: &Path) -> Result<i32> {
    let exe = std::env::current_exe().ok();
    let shown = exe.as_deref().map_or("?".to_string(), |p| p.display().to_string());
    println!("skiff     {} (skiffd {}) {shown}", env!("CARGO_PKG_VERSION"), skiff_core::VERSION);
    if let Some(w) = exe.as_deref().and_then(|e| path_warning(e, &std::env::var_os("PATH").unwrap_or_default())) {
        eprintln!("skiff: warning: {w}");
    }
    for f in stale_templates() {
        eprintln!("skiff: warning: {} is edited and its template changed. Run: {}", f.file, f.scope.diff_command());
    }
    let c = crate::connect(socket).await?;
    let info = c.daemon_info().await?;
    let (version, protocol) = (info.version.clone(), info.protocol);
    if version != skiff_core::VERSION {
        eprintln!("skiff: warning: {}", crate::daemon::advice(&c, &info).await);
    }
    let pid = info.pid.map(|p| p as i32).or(c.daemon_pid).map_or("?".to_string(), |p| p.to_string());
    println!("skiffd    {version}");
    let note = if protocol == skiff_core::PROTOCOL {
        String::new()
    } else if skiff_core::compatible_protocol(protocol) {
        format!(" (this skiff speaks {} and works with it)", skiff_core::PROTOCOL)
    } else {
        format!(" (this skiff speaks {})", skiff_core::PROTOCOL)
    };
    println!("protocol  {protocol}{note}");
    println!("pid       {pid}");
    println!("reload    {}", info.reload_state.map_or("no".to_string(), |v| format!("yes (handover {v})")));
    println!("socket    {}", socket.display());
    let mut stuck = false;
    // An older skiffd keeps no event log: nothing prints for it.
    let log = c.events_status().await.ok().flatten();
    let (log_lines, failure, log_stuck) = log.as_ref().map(|l| event_lines(l, skiff_core::session::now_ms())).unwrap_or_default();
    stuck |= log_stuck;
    for l in log_lines {
        println!("{l}");
    }
    if protocol < 27 {
        println!("watcher   unknown (skiffd speaks {protocol})");
    } else {
        let all = crate::sessions::sorted(&c).await?;
        let live = |s: &&SessionInfo| s.state != skiff_core::session::SessionState::Done;
        let agent = all.iter().find(|s| s.coordinator && live(s));
        let held = watch_lock_held(socket);
        // How far the watcher is behind the event log it wakes on.
        let lag = log.as_ref().and_then(|l| l.subs.iter().find(|s| s.name == "watcher")).map(|s| format!("   lag {}", s.lag)).unwrap_or_default();
        println!("watcher   {}{lag}", watcher_line(agent, || held, &socket.with_extension("watch.log")));
        stuck |= no_watcher(&all, held, skiff_core::session::now_ms());
        let (lines, notice_stuck) = notices(&all);
        stuck |= notice_stuck;
        for (i, l) in lines.iter().enumerate() {
            println!("{}{l}", if i == 0 { "notices   " } else { "          " });
        }
    }
    if let Some(low) = crate::ledger::low() {
        println!("ledger    low   {low}");
    }
    if let Some(failure) = failure {
        println!("{failure}");
    }
    Ok(if stuck { STUCK } else { 0 })
}

/// The `events` and `subs` lines, the `failure` line, and whether the log is
/// stuck: it does not write.
fn event_lines(log: &skiff_core::events::LogStatus, now: u64) -> (Vec<String>, Option<String>, bool) {
    use skiff_core::{
        events::{LOW, OK},
        files::human,
    };
    let mut lines = Vec::new();
    // `low` is a warning: the log writes.
    let stuck = log.state != OK && log.state != LOW;
    let free = log.free.map(|f| format!("   free {}", human(f))).unwrap_or_default();
    if stuck {
        lines.push(format!("events    {}: {}{free}", log.state, log.why.as_deref().unwrap_or("no cause given")));
    } else {
        let last = match log.last_commit_at {
            0 => "no commit yet".to_string(),
            at => format!("last commit {:.1} s ago", now.saturating_sub(at) as f64 / 1000.0),
        };
        lines.push(format!("events    {}   seq {}   oldest {}   {}{free}   {last}", log.state, log.head, log.oldest, human(log.bytes)));
    }
    let width = log.subs.iter().map(|s| s.name.chars().count()).max().unwrap_or(0);
    for (i, s) in log.subs.iter().enumerate() {
        let head = if i == 0 { "subs      " } else { "          " };
        lines.push(format!("{head}{:width$}   lag {}{}", s.name, s.lag, if s.held { "" } else { "   not followed" }));
    }
    // Stuck: the journal has rows that are not events, and the last read failed.
    let mut stuck = stuck;
    if let Some(i) = &log.ingest {
        use skiff_core::events::{FAILED, NO_JOURNAL};
        let what = match i.state.as_str() {
            NO_JOURNAL => "the ledger has no journal. Run a skiff ledger command".to_string(),
            FAILED => format!("ledger failed: {}   journal {} of {}", i.error.as_deref().unwrap_or("no cause given"), i.high, i.journal),
            state => format!("ledger {state}   journal {} of {}", i.high, i.journal),
        };
        stuck |= i.state == FAILED && i.high < i.journal;
        lines.push(format!("ingest    {what}"));
    }
    let failure = log.failure.as_ref().map(|f| {
        let end = match f.recovered_at {
            Some(at) => format!("recovered {}, {} events not recorded", clock(at), f.lost),
            None => "not recovered".to_string(),
        };
        format!("failure   {} {} ({end})", clock(f.at), f.what)
    });
    (lines, failure, stuck)
}

/// The instruction files that are edited and whose template changed. Reads
/// only. A config, folder or file that Skiff cannot read gives no warning of
/// its own: status reports on the daemon, and other commands report those
/// faults. A file that cannot be read does not hide the others.
fn stale_templates() -> Vec<skiff_client::skipper::FileStatus> {
    let Ok(cfg) = skiff_core::config::load() else { return Vec::new() };
    let rows = skiff_client::skipper::instructions_each(&cfg).unwrap_or_default();
    rows.into_iter().flatten().filter(|f| f.status == skiff_client::skipper::Status::EditedTemplateChanged).collect()
}

/// `skiff status --json`: for a program, such as the app's check of a Host
/// over ssh. No warnings and no starts: exit 1 when no skiffd answers.
pub async fn status_json(socket: &Path) -> i32 {
    let (daemon, events) = match crate::connect(socket).await {
        Ok(c) => (c.daemon_info().await.ok(), c.events_status().await.ok().flatten()),
        Err(_) => (None, None),
    };
    let skiffd = daemon.as_ref().map(|i| {
        serde_json::json!({
            "version": i.version,
            "protocol": i.protocol,
            "pid": i.pid,
            "host_id": i.identity.as_ref().map(|id| id.host_id.clone()),
        })
    });
    let templates: Vec<_> = stale_templates()
        .iter()
        .map(|f| serde_json::json!({ "file": f.file, "scope": f.scope.arg(), "command": f.scope.diff_command() }))
        .collect();
    let out = serde_json::json!({
        "skiff": env!("CARGO_PKG_VERSION"),
        "protocol": skiff_core::PROTOCOL,
        "socket": socket.display().to_string(),
        "skiffd": skiffd,
        "events": events,
        "templates": templates,
    });
    println!("{out}");
    if daemon.is_some() { 0 } else { 1 }
}

/// A Skipper has run for [`NO_WATCHER_MS`] and no watcher holds the lock.
fn no_watcher(all: &[SessionInfo], held: bool, now: u64) -> bool {
    let runs = |s: &&SessionInfo| s.state != skiff_core::session::SessionState::Done && (s.coordinator || s.skipper.is_some());
    !held && all.iter().filter(runs).any(|s| now.saturating_sub(s.started_at) > NO_WATCHER_MS)
}

/// "70 s" under two minutes, else "4 min".
fn age(secs: i64) -> String {
    if secs < 120 {
        format!("{} s", secs.max(0))
    } else {
        format!("{} min", secs / 60)
    }
}

/// The `notices` lines of `skiff status`, one for each Skipper with a notice
/// that is not processed, read from the ledger's outbox. True when one is
/// stuck: the person was told of it, or it is held for more than a minute.
/// No ledger, or one that cannot be read, gives no line.
fn notices(all: &[SessionInfo]) -> (Vec<String>, bool) {
    use crate::ledger::outbox;
    let Some(db) = crate::ledger::path().ok().and_then(|f| outbox::open(&f).ok().flatten()) else { return (Vec::new(), false) };
    let owners = outbox::owners(&db).unwrap_or_default();
    let mut rows: Vec<(String, String)> = Vec::new();
    let mut stuck = false;
    for owner in owners {
        let list = outbox::open_notices(&db, &owner).unwrap_or_default();
        let live = |s: &&SessionInfo| s.state != skiff_core::session::SessionState::Done;
        let session = all.iter().filter(live).find(|s| if owner == crate::ledger::GRAND { s.coordinator } else { !s.coordinator && s.skipper.as_deref() == Some(owner.as_str()) });
        let name = match session {
            Some(s) => resolve::display_name(s).into_owned(),
            None => format!("{owner} (no session)"),
        };
        let oldest = |delivered: bool| list.iter().filter(|n| n.delivered == delivered).map(|n| n.age_s).max();
        let count = |delivered: bool| list.iter().filter(|n| n.delivered == delivered).count();
        let mut parts = Vec::new();
        if let Some(a) = oldest(false) {
            let mut part = format!("{} queued ({})", count(false), age(a));
            // The watcher says why it holds them, once they wait for a minute.
            if let Some(f) = session.and_then(|s| s.watch.as_ref()).and_then(|w| w.failure.as_ref()).filter(|f| f.kind == "held") {
                let since = (skiff_core::session::now_ms().saturating_sub(f.at) / 1000) as i64;
                part = format!("{} queued, held {}: {}", count(false), age(since), f.message);
                stuck = true;
            }
            parts.push(part);
        }
        if let Some(a) = oldest(true) {
            parts.push(format!("{} delivered, not processed ({})", count(true), age(a)));
        }
        let told = list.iter().filter(|n| n.escalated).count();
        if told > 0 {
            parts.push(format!("{told} overdue"));
            stuck = true;
        }
        rows.push((name, parts.join("; ")));
    }
    let width = rows.iter().map(|(n, _)| n.chars().count()).max().unwrap_or(0);
    (rows.into_iter().map(|(n, p)| format!("{n:width$}   {p}")).collect(), stuck)
}

/// The `watcher` line of `skiff status`, for the Skiff agent's session.
/// `lock_held` is asked only when no watcher registered: then a held lock
/// means a watcher that does not register (an older `skiff watch`) runs.
fn watcher_line(agent: Option<&SessionInfo>, lock_held: impl FnOnce() -> bool, log: &Path) -> String {
    let Some(s) = agent else { return "no Skiff agent session".into() };
    let who = format!("{} ({})", resolve::display_name(s), print::short_id(&s.id));
    let Some(w) = &s.watch else {
        return if lock_held() {
            format!("none for {who}. The watch lock is held: an older skiff watch runs. See {}", log.display())
        } else {
            format!("none for {who}")
        };
    };
    let pids = w.pids.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
    let mut line = match w.pids.len() {
        0 | 1 => format!("runs for {who} since {}, pid {}", clock(w.since), if pids.is_empty() { "?" } else { &pids }),
        n => format!("{n} run for {who}, pids {pids}"),
    };
    if let Some(f) = &w.failure {
        line.push_str(&format!("  last failure {} {}: {}", clock(f.at), f.kind, f.message));
    }
    line
}

/// Another process holds the watch lock beside the socket.
fn watch_lock_held(socket: &Path) -> bool {
    std::fs::File::open(socket.with_extension("watch.lock"))
        .is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Unix ms as `HH:MM` in the zone and clock of Settings › Appearance.
fn clock(ms: u64) -> String {
    crate::clock::clock().time_ms(ms)
}

/// Why the `skiff` a shell runs is not `exe`: another one comes first on
/// `path`, or none is on it. An old copy first gives old commands.
fn path_warning(exe: &Path, path: &std::ffi::OsStr) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let first = std::env::split_paths(path)
        .map(|d| d.join("skiff"))
        .find(|f| f.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0));
    let Some(first) = first else {
        return Some(format!("no skiff is on PATH. A shell runs none, and this one is {}", exe.display()));
    };
    let same = |a: &Path, b: &Path| matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b);
    (!same(&first, exe)).then(|| format!("the first skiff on PATH is {}, not this one ({}). A shell runs that one", first.display(), exe.display()))
}

/// The agents, then the task types with the command each one starts. JSON:
/// `{"agents": [...], "tasks": [...]}`, so Skipper and the skill read one source.
pub async fn agents(c: &Client, json: bool) -> Result<()> {
    let agents = c.list_agents().await?;
    let cfg = skiff_core::config::load()?;
    let tasks = skiff_core::tasks::resolve(&cfg.skiff_agent.tasks, &agents, &skiff_client::skipper::configured(&cfg)?);
    if json {
        return print::json(&serde_json::json!({ "agents": agents, "tasks": tasks }));
    }
    let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
    let rows: Vec<Vec<String>> = agents
        .iter()
        .map(|a| vec![a.id.clone(), yes(a.installed), yes(a.enabled), a.command.clone()])
        .collect();
    print::table(&["ID", "INSTALLED", "ENABLED", "COMMAND"], &rows);
    if !tasks.is_empty() {
        println!();
        print::table(&["TYPE", "AGENT", "MODEL", "INSTRUCTIONS", "COMMAND"], &task_rows(&tasks));
    }
    Ok(())
}

/// A task type per row. A row that starts nothing shows why in COMMAND.
fn task_rows(tasks: &[skiff_core::tasks::TaskType]) -> Vec<Vec<String>> {
    tasks
        .iter()
        .map(|t| {
            let cmd = match (&t.command, &t.error) {
                (Some(c), None) => c.clone(),
                (Some(c), Some(e)) => format!("{c}  ({e})"),
                (None, e) => format!("error: {}", e.as_deref().unwrap_or("none")),
            };
            let file = t.instructions.map_or_else(|| "none".into(), |n| format!("{n} B"));
            vec![t.name.clone(), t.agent.clone(), t.model.clone().unwrap_or_else(|| "-".into()), file, cmd]
        })
        .collect()
}

/// From projects.toml, read here as the app reads it. Closed projects too.
pub fn projects(json: bool) -> Result<()> {
    let list = skiff_core::project::list()?;
    if json {
        return print::json(&list);
    }
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|p| {
            let state = project_state(p);
            let kind = match p.kind {
                ProjectKind::Git => "git",
                ProjectKind::Folder => "folder",
            };
            vec![p.name.clone(), p.short.clone(), kind.into(), print::tilde(&p.path), p.agents.join(","), state]
        })
        .collect();
    print::table(&["NAME", "SHORT", "KIND", "PATH", "AGENTS", "STATE"], &rows);
    Ok(())
}

/// The STATE cell. A plain folder has no worktrees to count: `-`.
fn project_state(p: &skiff_core::project::Project) -> String {
    if p.closed {
        "closed".to_string()
    } else if let Some(e) = &p.error {
        format!("error: {e}")
    } else if p.kind == ProjectKind::Folder {
        "-".to_string()
    } else {
        format!("{} worktrees", p.worktrees.len())
    }
}

#[cfg(test)]
mod tests {
    use std::{os::unix::fs::PermissionsExt, path::PathBuf};

    use super::{event_lines, no_watcher, path_warning, project_state};

    /// #325: `low` is a warning. The log writes, so nothing is stuck; a log
    /// that does not write is.
    #[test]
    fn a_low_disk_is_a_warning_and_a_degraded_log_is_stuck() {
        let mut log = skiff_core::events::LogStatus { state: "low".into(), head: 7, oldest: 1, free: Some(12 * 1024 * 1024), ..Default::default() };
        let (lines, _, stuck) = event_lines(&log, 0);
        assert!(!stuck);
        assert!(lines[0].starts_with("events    low   seq 7   oldest 1") && lines[0].contains("free 12"), "{lines:?}");
        log.state = "degraded".into();
        log.why = Some("the disk that holds events.db is full".into());
        let (lines, _, stuck) = event_lines(&log, 0);
        assert!(stuck);
        assert!(lines[0].starts_with("events    degraded: the disk that holds events.db is full   free 12"), "{lines:?}");
    }

    /// `skiff status` exits 3 when a Skipper has run for 30 s with no watcher (#320).
    #[test]
    fn a_skipper_with_no_watcher_for_30_s_is_stuck() {
        let session = |coordinator: bool, state: &str| -> skiff_core::session::SessionInfo {
            serde_json::from_value(serde_json::json!({
                "id": "a", "label": "a", "role": "agent", "cwd": "/", "command": "claude", "args": [], "state": state,
                "cols": 80, "rows": 24, "pid": null, "exit_code": null, "unread": false, "coordinator": coordinator, "started_at": 1_000,
            }))
            .unwrap()
        };
        let skipper = [session(true, "idle")];
        assert!(no_watcher(&skipper, false, 40_000));
        // A watcher holds the lock, or skiffd has had no time to start one.
        assert!(!no_watcher(&skipper, true, 40_000));
        assert!(!no_watcher(&skipper, false, 20_000));
        // No Skipper runs: the watcher ends by itself.
        assert!(!no_watcher(&[session(false, "idle")], false, 40_000));
        assert!(!no_watcher(&[session(true, "done")], false, 40_000));
    }

    #[test]
    fn a_plain_folder_counts_no_worktrees() {
        let project = |kind: &str| -> skiff_core::project::Project {
            serde_json::from_value(serde_json::json!({
                "name": "docs", "short": "doc", "path": "/docs", "color": null, "agents": [], "error": null, "kind": kind,
                "worktrees": [{ "path": "/docs", "branch": null, "head": "", "is_main": true, "locked": false, "prunable": false }],
            }))
            .unwrap()
        };
        assert_eq!(project_state(&project("folder")), "-");
        assert_eq!(project_state(&project("git")), "1 worktrees");
    }

    fn bin(dir: &PathBuf) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let f = dir.join("skiff");
        std::fs::write(&f, "").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        f
    }

    #[test]
    fn warns_when_another_skiff_comes_first_on_path() {
        let root = std::env::temp_dir().join(format!("skiff-status-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new, empty) = (root.join("old"), root.join("new"), root.join("empty"));
        let (old_bin, new_bin) = (bin(&old), bin(&new));
        std::fs::create_dir_all(&empty).unwrap();
        let path = |dirs: &[&PathBuf]| std::env::join_paths(dirs).unwrap();
        assert_eq!(path_warning(&new_bin, &path(&[&empty, &new, &old])), None);
        assert!(path_warning(&new_bin, &path(&[&old, &new])).unwrap().contains(&old_bin.display().to_string()));
        assert!(path_warning(&new_bin, &path(&[&empty])).unwrap().starts_with("no skiff"));
        // A file that cannot run is skipped, as a shell skips it.
        std::fs::set_permissions(&old_bin, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(path_warning(&new_bin, &path(&[&old, &new])), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

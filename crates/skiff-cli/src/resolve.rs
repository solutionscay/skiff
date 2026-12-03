//! Finds a session from what the user typed: a full id, a unique id prefix,
//! or an exact name. Groups the same way. `.` is the pane this runs in, from
//! `SKIFF_SESSION`, or the group that holds it.

use std::borrow::Cow;

use anyhow::{anyhow, bail, Result};
use skiff_core::{
    config::Config,
    group::Group,
    session::{Role, SessionInfo},
};

/// What the app calls a session's program: its file name, else the role.
pub fn agent_name(s: &SessionInfo) -> String {
    if s.command.is_empty() {
        return crate::sessions::role(s.role).to_string();
    }
    std::path::Path::new(&s.command)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| s.command.clone())
}

/// The name the sidebar shows, as the app's `taskTitle`: the user's name;
/// then for an agent its label before its title, for others the title
/// first; else the program.
pub fn display_name(s: &SessionInfo) -> Cow<'_, str> {
    let title = s.title.as_deref().unwrap_or("");
    let (first, second) = if s.role == Role::Agent { (s.label.as_str(), title) } else { (title, s.label.as_str()) };
    [s.name.as_deref().unwrap_or(""), first, second]
        .into_iter()
        .find(|n| !n.is_empty())
        .map_or_else(|| Cow::Owned(agent_name(s)), Cow::Borrowed)
}

/// One session for `arg`. No match or more than one is an error that names
/// the candidates. "<scope> Skipper" is that project's or fleet's marked
/// Skipper, never a session that only has the name.
pub fn session<'a>(all: &'a [SessionInfo], arg: &str) -> Result<&'a SessionInfo> {
    let cfg = skiff_core::config::load().unwrap_or_default();
    resolve_session(all, arg, |scope| skipper_of(&cfg, all, scope))
}

/// Remote names come from the selected Host's live inventory. This computer
/// does not know that Host's projects, so "<scope> Skipper" is the session
/// marked with `scope` or its fleet scope, else an error.
pub fn remote_session<'a>(all: &'a [SessionInfo], arg: &str) -> Result<&'a SessionInfo> {
    resolve_session(all, arg, |scope| {
        Some(
            marked(all, scope)
                .or_else(|| marked(all, &skiff_client::skipper::fleet_scope(scope)))
                .ok_or_else(|| no_skipper(scope)),
        )
    })
}

/// The running Skipper marked with `mark`.
fn marked<'a>(all: &'a [SessionInfo], mark: &str) -> Option<&'a SessionInfo> {
    all.iter().find(|s| s.exit_code.is_none() && !s.coordinator && s.skipper.as_deref() == Some(mark))
}

fn no_skipper(scope: &str) -> anyhow::Error {
    anyhow!("no {scope} Skipper runs")
}

/// The Skipper "<scope> Skipper" names: a project's marked Skipper, else the
/// running Skipper of its fleet; or a fleet's marked Skipper. None when
/// `scope` is no project or fleet: the argument is a plain name.
fn skipper_of<'a>(cfg: &Config, all: &'a [SessionInfo], scope: &str) -> Option<Result<&'a SessionInfo>> {
    let found = if let Some(p) = cfg.projects.iter().find(|p| p.name == scope) {
        marked(all, scope).or_else(|| p.fleet.as_deref().and_then(|f| marked(all, &skiff_client::skipper::fleet_scope(f))))
    } else if cfg.projects.iter().any(|p| p.fleet.as_deref() == Some(scope)) {
        marked(all, &skiff_client::skipper::fleet_scope(scope))
    } else {
        return None;
    };
    Some(found.ok_or_else(|| no_skipper(scope)))
}

fn resolve_session<'a>(
    all: &'a [SessionInfo], arg: &str,
    alias: impl FnOnce(&str) -> Option<Result<&'a SessionInfo>>,
) -> Result<&'a SessionInfo> {
    if arg.is_empty() {
        bail!("empty session argument");
    }
    if arg == "." {
        let id = here()?;
        return all.iter().find(|s| s.id == id).ok_or_else(|| anyhow!("this pane's session {id} is gone"));
    }
    if let Some(s) = all.iter().find(|s| s.id == arg) {
        return Ok(s);
    }
    if let Some(found) = arg.strip_suffix(" Skipper").and_then(alias) {
        return found;
    }
    let found: Vec<&SessionInfo> = all
        .iter()
        .filter(|s| s.id.starts_with(arg) || display_name(s) == arg)
        .collect();
    match found.as_slice() {
        [s] => Ok(s),
        [] => bail!("no session matches {arg:?}"),
        many => {
            let list: Vec<String> = many
                .iter()
                .map(|s| format!("  {}  {}", crate::print::short_id(&s.id), display_name(s)))
                .collect();
            bail!("{arg:?} matches {} sessions:\n{}", many.len(), list.join("\n"))
        }
    }
}

/// One group for `arg`: a full id, a unique id prefix, or an exact name.
pub fn group<'a>(all: &'a [Group], arg: &str) -> Result<&'a Group> {
    if arg.is_empty() {
        bail!("empty group argument");
    }
    if arg == "." {
        let id = here()?;
        return all
            .iter()
            .find(|g| g.layout.sessions().contains(&id))
            .ok_or_else(|| anyhow!("this pane is in no group"));
    }
    if let Some(g) = all.iter().find(|g| g.id == arg) {
        return Ok(g);
    }
    let found: Vec<&Group> = all
        .iter()
        .filter(|g| g.id.starts_with(arg) || g.name == arg)
        .collect();
    match found.as_slice() {
        [g] => Ok(g),
        [] => bail!("no group matches {arg:?}"),
        many => {
            let list: Vec<String> = many
                .iter()
                .map(|g| format!("  {}  {}", crate::print::short_id(&g.id), g.name))
                .collect();
            bail!("{arg:?} matches {} groups:\n{}", many.len(), list.join("\n"))
        }
    }
}

/// The session this process runs in. skiffd sets `SKIFF_SESSION` in every pane.
pub fn here() -> Result<String> {
    std::env::var("SKIFF_SESSION")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("`.` works only inside a Skiff pane (SKIFF_SESSION is not set)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, name: &str, skipper: Option<&str>) -> SessionInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "label": id, "role": "agent", "cwd": "/", "command": "claude", "args": [],
            "state": "idle", "cols": 80, "rows": 24, "pid": null, "exit_code": null, "skipper": skipper,
        }))
        .unwrap()
    }

    fn cfg() -> Config {
        serde_json::from_value(serde_json::json!({ "project": [
            { "name": "web", "path": "/web", "fleet": "Harbor" },
            { "name": "api", "path": "/api" },
        ]}))
        .unwrap()
    }

    fn local<'a>(all: &'a [SessionInfo], arg: &str) -> Result<&'a SessionInfo> {
        let cfg = cfg();
        resolve_session(all, arg, |scope| skipper_of(&cfg, all, scope))
    }

    #[test]
    fn a_scope_skipper_is_never_a_name_match() {
        let worker = s("w1", "web Skipper", None);
        let fleet = s("f1", "Harbor Skipper", Some("fleet:Harbor"));
        // A project in a fleet whose Skipper runs: the fleet Skipper.
        assert_eq!(local(&[worker.clone(), fleet.clone()], "web Skipper").unwrap().id, "f1");
        assert_eq!(remote_session(&[worker.clone(), fleet.clone()], "Harbor Skipper").unwrap().id, "f1");
        // Nothing marked: an error, not the worker that has the name.
        assert_eq!(local(&[worker.clone()], "web Skipper").unwrap_err().to_string(), "no web Skipper runs");
        assert_eq!(remote_session(&[worker.clone()], "web Skipper").unwrap_err().to_string(), "no web Skipper runs");
        let api = s("a1", "api Skipper", None);
        assert_eq!(local(&[api.clone()], "api Skipper").unwrap_err().to_string(), "no api Skipper runs");
        // The marked project Skipper comes first.
        let marked = s("m1", "x", Some("web"));
        assert_eq!(local(&[worker, fleet, marked.clone()], "web Skipper").unwrap().id, "m1");
        assert_eq!(remote_session(&[marked], "web Skipper").unwrap().id, "m1");
        // No project or fleet of that name: a plain name.
        assert_eq!(local(&[s("o1", "old Skipper", None)], "old Skipper").unwrap().id, "o1");
    }
}

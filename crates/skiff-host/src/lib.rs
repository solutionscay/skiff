//! `skiff-host`: the Host's data-plane service (M4). It speaks the Host
//! envelope on its own socket beside skiffd's and answers projects, Git
//! status, diff text, worktree files (M5), project backgrounds, and
//! Skipper's ledger, results and settings (M6) from the Host's own config,
//! disk and git, the account's folders for the picker (`folders@1`), each
//! agent's plan usage from its own usage command (`agent_usage@1`), and is
//! the writer of the Host's `[[project]]` tables, `[agents]`, `[skiff_agent]`
//! and project worktrees, the starter of Skipper's session there and the
//! keeper of its watcher ([`skipper`]), through
//! the same `skiff-core` code the app ran before. It holds no PTY and no session:
//! restarting it never touches skiffd or a terminal (#62, M1f topology).
//!
//! Identity: the same durable `host_id` store skiffd reads, beside the
//! selected `projects.toml`, so both endpoints of one Host agree. Its
//! `instance_id` is its own and changes on every start.
pub mod folders;
mod events;
mod images;
mod ledger;
mod schedules;
mod session_log;
mod tasks;
pub mod skipper;
mod transport;
mod usage;

use std::{
    collections::BTreeMap,
    path::Path,
};

use skiff_core::{config::{self, ProjectConfig}, files, git, project, session::SessionInfo};
use skiff_host_api::{
    Capability, ChangeStatus, EntryKind, Error, FileContent, Hello, Host, HostChange, HostDiff, HostEntry,
    HostFile, HostBranch, HostBranches, HostFolder, HostId, HostImage, HostListing, HostProject, HostWorktree, InstanceId, Limits,
    ProjectEdit, ReadPurpose, Request, Response, API_MAJOR,
};

pub use transport::{admitted, bind, handle, keep, serve, BoundSocket, MAX_FRAME, MAX_IN_FLIGHT};
use ledger::{ledger_result, ledger_rows};
pub use ledger::set_this_mac;

/// What this service offers.
pub fn capabilities() -> Vec<Capability> {
    let mut all = vec![
        Capability::projects(),
        Capability::projects_watch(),
        Capability::data_events(),
        Capability::git_status(),
        Capability::git_diff(),
        Capability::project_config(),
        Capability::worktrees(),
        Capability::files(),
        Capability::file_reveal(),
        Capability::project_assets(),
        Capability::folders(),
        Capability::ledger_read(),
        Capability::session_log(),
        Capability::schedules(),
        Capability::skipper_settings(),
        Capability::skipper_config(),
        Capability::skipper_config_move(),
        Capability::skipper_file(),
        Capability::skipper_run(),
        Capability::skipper_run_fleets(),
        Capability::skipper_watch_log(),
        Capability::agent_config(),
        Capability::agent_programs(),
        Capability::program_paths(),
        Capability::agent_usage(),
        Capability::task_check(),
        Capability::drops(),
        Capability::drops_limit(),
        Capability::image_cache(),
        Capability::image_cache_ranges(),
        Capability::disk_use(),
        Capability::skipper_cleanup(),
    ];
    // Off until the apps' task dialogs ship: a Host that offers no
    // `task_send` refuses its requests as any family it does not offer.
    if tasks::OFFERED {
        all.push(Capability::task_send());
    }
    all
}

/// This run's Hello: the Host's durable id from the store beside the
/// selected `projects.toml`, and a new instance id. Without an id the
/// service does not start: a data plane that cannot say which Host it is
/// must never be paired with one.
pub fn hello() -> anyhow::Result<Hello> {
    let host_id = skiff_core::host_identity::load(&skiff_core::host_identity::path())?;
    Ok(Hello {
        host: Host {
            host_id: HostId::try_from(host_id).map_err(anyhow::Error::msg)?,
            os: std::env::consts::OS.into(),
            account: skiff_core::host_identity::account(),
        },
        instance_id: InstanceId::try_from(uuid::Uuid::new_v4().to_string()).map_err(anyhow::Error::msg)?,
        service_versions: BTreeMap::from([("skiff-host".into(), version())]),
        api_major: API_MAJOR,
        capabilities: capabilities(),
        limits: Limits { max_frame_bytes: MAX_FRAME, max_in_flight: MAX_IN_FLIGHT },
    })
}

/// This service's version, with its build as SemVer build metadata
/// (`0.6.26+<build id>`, `0.6.26+<build id>.debug` from a debug build): the
/// app replaces a service of its own version from another build, and a
/// release app leaves a debug build's alone (`data::stale_service`).
fn version() -> String {
    let debug = if cfg!(debug_assertions) { skiff_client::host::data::DEBUG } else { "" };
    match std::env::current_exe().ok().as_deref().and_then(skiff_client::skipper::build_of) {
        Some(build) => format!("{}+{build}{debug}", skiff_core::VERSION),
        None => skiff_core::VERSION.into(),
    }
}

/// One request. A family this service does not offer is refused before it
/// runs, as the Hello says.
pub async fn answer(request: Request, hello: &Hello) -> Result<Response, Error> {
    let Some(capability) = request.capability() else {
        return Ok(Response::Hello { hello: hello.clone() });
    };
    hello.require(&capability)?;
    // The Host's own sessions, read before a worktree goes: never the client's word.
    let sessions = match &request {
        Request::WorktreeRemove { .. } => live_sessions().await?,
        _ => Vec::new(),
    };
    // The ledger's buckets need them too. Without them, a sent task counts as
    // worked on, as in `skiff ledger ls`.
    let ledger_sessions = match &request {
        Request::LedgerRows | Request::ScheduleList | Request::SessionLog { tasks: true, .. } => live_sessions().await.ok(),
        _ => None,
    };
    if let Request::ResolvePrograms { names } = request {
        let client = skipper::connect().await?;
        let lookup = async {
            if client.daemon_info().await?.protocol < skiff_core::RESOLVE_PROGRAMS_PROTOCOL {
                return Ok(None);
            }
            client.resolve_programs(names).await.map(Some)
        };
        return match tokio::time::timeout(SESSIONS_TIMEOUT, lookup).await {
            Ok(Ok(Some(paths))) => Ok(Response::ProgramPaths { paths }),
            Ok(Ok(None)) => Err(Error::UnsupportedCapability { capability }),
            Ok(Err(e)) => Err(Error::OperationFailed { message: e.to_string() }),
            Err(_) => Err(Error::TimedOut),
        };
    }
    if let Request::CheckTask { token, name } = request {
        let check = async {
            let client = skipper::connect().await?;
            let info = client.daemon_info().await.map_err(failed)?;
            if !info.features.iter().any(|f| f == skiff_core::protocol::FEATURE_TASK_CHECK) {
                return Err(Error::UnsupportedCapability { capability });
            }
            client.check_task(token, name).await.map_err(failed)?;
            Ok(Response::Ok)
        };
        return tokio::time::timeout(std::time::Duration::from_secs(3), check).await.map_err(|_| Error::TimedOut)?;
    }
    if let Request::UsageRead { refresh } = request {
        return Ok(Response::Usage { agents: usage::answer(refresh).await? });
    }
    if matches!(request, Request::FolderPlaces) {
        note_in_use().await;
    }
    if matches!(request, Request::DiskStores) {
        return Ok(Response::DiskStores { stores: skiff_client::stores::disk_stores().await });
    }
    if matches!(
        request,
        Request::SkipperRows
            | Request::SkipperRemove { .. }
            | Request::SkipperAdd { .. }
            | Request::SkipperEdit { .. }
            | Request::SkipperFileRead { .. }
            | Request::SkipperFileWrite { .. }
            | Request::SkipperFileReset { .. }
            | Request::SkipperFolderMove { .. }
            | Request::SkipperOpen { .. }
            | Request::SkipperWatch { .. }
            | Request::SkipperWatchLog
            | Request::SkipperProject { .. }
            | Request::SkipperFleet { .. }
            | Request::FleetTakeoverPreview { .. }
            | Request::FleetTakeover { .. }
            | Request::FleetRename { .. }
            | Request::AgentConfig
            | Request::AgentEdit { .. }
    ) {
        return skipper::answer(request).await;
    }
    if matches!(request, Request::TaskSend { .. } | Request::TaskStart { .. } | Request::TaskStatus { .. }) {
        return tasks::answer(request).await;
    }
    let host_id = hello.host.host_id.clone();
    if let Request::SessionLog { from, to, min_ms, tasks } = request {
        let read = move || session_log::session_log(host_id, from, to, min_ms, tasks, ledger_sessions.as_deref());
        let mut log = tokio::task::spawn_blocking(read).await.unwrap_or_else(|e| Err(failed(e)))?;
        // The history of the rows, from skiffd's event log.
        if tasks {
            session_log::attach_changes(&mut log).await;
        }
        return Ok(Response::SessionLog { log: Box::new(log) });
    }
    blocking(move || match request {
        Request::SessionLog { from, to, min_ms, tasks } => {
            Ok(Response::SessionLog { log: Box::new(session_log::session_log(host_id, from, to, min_ms, tasks, ledger_sessions.as_deref())?) })
        }
        Request::ProjectList => {
            let (rows, revision) = project::list_with_revision().map_err(failed)?;
            Ok(Response::Projects { projects: rows.into_iter().map(host_project).collect(), revision: Some(revision) })
        }
        Request::ProjectGet { name } => {
            let p = project::find(&name).map_err(refused)?;
            Ok(Response::Project { project: Box::new(host_project(project::Project::from_config(&p))) })
        }
        Request::GitChanges { worktree } => {
            // Held open before the check, so a folder swapped in after it
            // is refused rather than read.
            let root = git::Root::open(Path::new(&worktree));
            let worktree = known_worktree(&worktree, Reach::Git)?;
            let read = git::changes_in(&root.map_err(failed)?, &worktree).map_err(failed)?;
            Ok(Response::Changes { changes: read.files.into_iter().map(host_change).collect(), base: read.base })
        }
        Request::GitDiff { worktree, file } => {
            // As for GitChanges: the folder held open before the check is
            // the one git and the untracked read must still name.
            let root = git::Root::open(Path::new(&worktree));
            let worktree = known_worktree(&worktree, Reach::Git)?;
            if let Some(f) = file.as_deref().filter(|f| !git::is_relative_file(f)) {
                return Err(Error::NotFound { message: format!("{f} is not a file path in this worktree") });
            }
            let diff = git::diff_in(&root.map_err(failed)?, &worktree, file.as_deref()).map_err(failed)?;
            Ok(Response::Diff { diff: host_diff(diff) })
        }
        Request::FileList { worktree, dir, follow_links, cursor } => {
            // As for GitChanges: held before the check, named after it.
            let root = git::Root::open(Path::new(&worktree));
            let worktree = known_worktree(&worktree, Reach::Files)?;
            let listing = files::list_page(&root.map_err(failed)?, &worktree, &dir, follow_links, cursor.unwrap_or(0)).map_err(unread)?;
            Ok(Response::Files { listing: host_listing(listing) })
        }
        Request::FileRead { worktree, file, purpose } => {
            let root = git::Root::open(Path::new(&worktree));
            let worktree = known_worktree(&worktree, Reach::Files)?;
            let purpose = match purpose {
                ReadPurpose::Preview => files::Purpose::Preview,
                ReadPurpose::Copy => files::Purpose::Copy,
            };
            let read = files::read_in(&root.map_err(failed)?, &worktree, &file, purpose).map_err(unread)?;
            Ok(Response::File { file: Box::new(host_file(read)) })
        }
        Request::FileReveal { worktree, file } => {
            let root = git::Root::open(Path::new(&worktree));
            let worktree = known_worktree(&worktree, Reach::Files)?;
            let path = match file {
                Some(file) => files::reveal_in(&root.map_err(failed)?, &worktree, &file).map_err(unread)?,
                None => worktree,
            };
            reveal_path(&path).map_err(failed)?;
            Ok(Response::Ok)
        }
        Request::ProjectBackground { project } => {
            let p = project::find(&project).map_err(refused)?;
            let configured = p.background.as_deref().filter(|b| !b.trim().is_empty())
                .ok_or_else(|| Error::NotFound { message: format!("{project} has no background image on this Host") })?;
            // Opened again here, never through a link: not the path the row named.
            let (mime, bytes) = files::read_background(&p.path, configured).map_err(unread)?;
            Ok(Response::Image { image: HostImage { mime, bytes, total: None } })
        }
        Request::FolderHome => Ok(Response::Path { path: folders::home()? }),
        Request::FolderList { path, hidden, filter } => Ok(Response::Folders { listing: folders::list(&path, hidden, filter.as_deref())? }),
        Request::FolderPlaces => Ok(Response::Places { places: folders::places()? }),
        Request::ProgramList { path } => Ok(Response::Programs { names: folders::programs(&path)? }),
        Request::FolderCreate { parent, name } => Ok(Response::Path { path: folders::create(&parent, &name)? }),
        Request::DropPut { name, bytes, upload, total, offset, finish, who } => images::drop_put(name, bytes, upload, total, offset, finish, who),
        Request::ImageList => images::image_list(),
        Request::ImageRead { path, thumb, offset, length } => images::image_read(path, thumb, offset, length),
        Request::ImageTouch { paths, who } => images::image_touch(paths, who),
        Request::ImageDelete { paths } => images::image_delete(paths),
        Request::ImagePin { paths, on } => images::image_pin(paths, on),
        Request::CacheUse => images::cache_use(),
        Request::SessionLogDays { days } => {
            config::set_log_days(days).map_err(failed)?;
            Ok(Response::Ok)
        }
        Request::LedgerRows => Ok(Response::Ledger { rows: ledger_rows(ledger_sessions.as_deref())? }),
        Request::ScheduleList => Ok(Response::Schedules { schedules: schedules::schedule_list(ledger_sessions.as_deref())? }),
        Request::CronPreview { cron } => Ok(Response::CronPreview { preview: schedules::cron_preview(&cron) }),
        Request::ScheduleCall { args } => schedules::schedule_call(&args).map(|_| Response::Ok),
        Request::LedgerStamp => {
            let file = skiff_client::ledger::path().map_err(failed)?;
            Ok(Response::LedgerStamp { stamp: skiff_client::ledger::stamp(&file) })
        }
        Request::ProjectsStamp => Ok(Response::ProjectsStamp { stamp: config::file_stamp(&config::config_path()) }),
        Request::LedgerResult { uid } => Ok(Response::File { file: Box::new(host_file(ledger_result(&uid)?)) }),
        Request::SkipperSettings => {
            let cfg = config::load().map_err(failed)?;
            Ok(Response::Skipper { settings: Box::new(skiff_client::skipper::settings(&cfg).map_err(failed)?) })
        }
        Request::ProjectInspect { path } => Ok(Response::Folder { folder: host_folder(config::inspect_folder(&host_folder_path(&path)?)) }),
        Request::ProjectInit { path } => {
            let path = host_folder_path(&path)?;
            if !path.is_dir() {
                return Err(Error::NotFound { message: "This folder is no longer on this Host.".into() });
            }
            git::init_repository(&path).map_err(failed)?;
            Ok(Response::Folder { folder: host_folder(config::inspect_folder(&path)) })
        }
        Request::ProjectAdd { path, revision, name, short, color } => {
            let path = host_folder_path(&path)?;
            let (added, revision) =
                config::edit_projects(&revision, || config::add_project(&path, name, short, color, None, Vec::new(), None)).map_err(refused)?;
            folders::recent::note([(added.path.to_string_lossy().into_owned(), folders::now_ms())]);
            Ok(Response::ProjectAdded {
                project: Box::new(host_project(project::Project::from_config(&added))),
                revision,
            })
        }
        Request::ProjectEdit { project, revision, edit } => {
            let p = project.as_str();
            let ((), revision) = config::edit_projects(&revision, || match &edit {
                ProjectEdit::Icon { icon } => config::set_project_icon(p, icon.as_deref()),
                ProjectEdit::Background { background } => config::set_project_background(p, background.as_deref()),
                ProjectEdit::Short { short } => config::set_project_short(p, short),
                ProjectEdit::Fleet { fleet } => config::set_project_fleet(p, fleet),
                ProjectEdit::Color { color } => config::set_project_color(p, color),
                ProjectEdit::Theme { theme } => config::set_project_theme(p, theme.as_deref()),
                ProjectEdit::Changes { on } => config::set_project_changes(p, *on),
                ProjectEdit::Files { on } => config::set_project_files(p, *on),
                ProjectEdit::BackgroundOpacity { percent } => config::set_project_background_opacity(p, *percent),
                ProjectEdit::Closed { closed } => config::set_project_closed(p, *closed),
            })
            .map_err(refused)?;
            Ok(Response::Revision { revision })
        }
        Request::ProjectArrange { revision, order, fleets } => {
            let fleets: Vec<(String, String)> = fleets.into_iter().map(|f| (f.project, f.fleet)).collect();
            let ((), revision) = config::edit_projects(&revision, || config::arrange_projects(&order, &fleets)).map_err(refused)?;
            Ok(Response::Revision { revision })
        }
        Request::ProjectRemove { project, revision } => {
            let ((), revision) = config::edit_projects(&revision, || config::remove_project(&project)).map_err(refused)?;
            Ok(Response::Revision { revision })
        }
        Request::WorktreeAdd { project, branch, base, checkout } => {
            let w = project::add_worktree(&project, &branch, base.as_deref(), checkout).map_err(refused)?;
            Ok(Response::Worktree { worktree: host_worktree(w) })
        }
        Request::BranchList { project } => {
            let (head, list) = project::branches(&project).map_err(refused)?;
            let branches = list.into_iter().map(|b| HostBranch { name: b.name, remote: b.remote, worktree: b.worktree }).collect();
            Ok(Response::Branches { branches: HostBranches { head, branches } })
        }
        Request::WorktreeRemove { project, path, force } => {
            project::remove_worktree(&project, Path::new(&path), force, &sessions).map_err(refused)?;
            Ok(Response::Ok)
        }
        _ => Err(Error::UnsupportedCapability { capability }),
    })
    .await
}

async fn blocking(f: impl FnOnce() -> Result<Response, Error> + Send + 'static) -> Result<Response, Error> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|e| Err(failed(e)))
}

pub(crate) fn failed(e: impl std::fmt::Display) -> Error {
    Error::OperationFailed { message: format!("{e:#}") }
}

/// A refused edit as its typed error: a stale revision or a name or folder
/// already taken is `conflict`, a bad value `invalid`, an unknown project
/// `not_found`. Anything else failed while it ran.
pub(crate) fn refused(e: anyhow::Error) -> Error {
    let message = format!("{e:#}");
    if e.downcast_ref::<config::Stale>().is_some() {
        return Error::Conflict { message };
    }
    match (e.downcast_ref::<config::Refused>(), e.downcast_ref::<project::Keep>()) {
        (Some(config::Refused::Invalid(_)), _) | (_, Some(project::Keep::Main)) => Error::Invalid { message },
        (Some(config::Refused::NoProject(_)), _) | (_, Some(project::Keep::NotFound(_))) => Error::NotFound { message },
        (Some(config::Refused::Taken(_)), _) | (_, Some(project::Keep::Live(_) | project::Keep::Dirty)) => {
            Error::Conflict { message }
        }
        _ => failed(e),
    }
}

/// A refused file read as its typed error; anything else failed while it ran.
fn unread(e: anyhow::Error) -> Error {
    let message = format!("{e:#}");
    match e.downcast_ref::<files::Refused>() {
        Some(files::Refused::Missing(_)) => Error::NotFound { message },
        Some(files::Refused::Invalid(_)) => Error::Invalid { message },
        None => failed(e),
    }
}

/// A folder the client names on this Host: absolute, or under its home as
/// `~/`. Never resolved against this service's working folder.
fn host_folder_path(path: &str) -> Result<std::path::PathBuf, Error> {
    let p = Path::new(path.trim());
    if !(p.is_absolute() || path.trim().starts_with("~/")) || path.chars().any(char::is_control) {
        return Err(Error::Invalid { message: format!("{path} is not a full folder path on this Host") });
    }
    Ok(p.to_path_buf())
}

/// How long the paired skiffd has to list its sessions.
pub(crate) const SESSIONS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The sessions of the skiffd this service is paired with, on this Host.
/// Without them nothing is removed: a worktree a session runs in must stay.
pub async fn live_sessions() -> Result<Vec<SessionInfo>, Error> {
    let socket = skiff_core::state::socket();
    let read = async {
        let client = skiff_client::Client::connect(&socket).await?;
        client.list_sessions().await
    };
    match tokio::time::timeout(SESSIONS_TIMEOUT, read).await {
        Ok(Ok(sessions)) => Ok(sessions),
        _ => Err(Error::OperationFailed {
            message: "Skiff cannot read this Host's sessions, so the worktree stays.".into(),
        }),
    }
}

/// Adds to Recent the folders this Host's sessions, groups and open
/// projects use. Best effort: without skiffd, Recent stays as it was.
async fn note_in_use() {
    let socket = skiff_core::state::socket();
    let read = async {
        let client = skiff_client::Client::connect(&socket).await?;
        anyhow::Ok((client.list_sessions().await?, client.list_groups().await?))
    };
    let mut seen: Vec<(String, u64)> = Vec::new();
    if let Ok(Ok((sessions, groups))) = tokio::time::timeout(SESSIONS_TIMEOUT, read).await {
        seen.extend(sessions.into_iter().map(|s| (s.cwd.to_string_lossy().into_owned(), s.started_at)));
        seen.extend(groups.into_iter().filter_map(|g| g.cwd).map(|c| (c, 0)));
    }
    let projects = tokio::task::spawn_blocking(config).await.ok().and_then(Result::ok).unwrap_or_default();
    seen.extend(projects.into_iter().filter(|p| !p.closed).map(|p| (p.path.to_string_lossy().into_owned(), 0)));
    let _ = tokio::task::spawn_blocking(move || folders::recent::note(seen)).await;
}

fn config() -> Result<Vec<ProjectConfig>, Error> {
    Ok(skiff_core::config::load().map_err(failed)?.projects)
}

/// What a request reads in a worktree: Git, or only its files.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    Git,
    Files,
}

/// `path` as a worktree of one of the Host's open projects, or `not_found`.
/// A plain folder project's folder is its only worktree: its files can be
/// read, Git cannot. The service reads in no other folder, whatever a client
/// names.
fn known_worktree(path: &str, reach: Reach) -> Result<std::path::PathBuf, Error> {
    let wanted = Path::new(path);
    for p in config()?.into_iter().filter(|p| !p.closed && p.path.is_dir()) {
        match git::list_worktrees(&p.path) {
            Ok(worktrees) => {
                if let Some(w) = worktrees.into_iter().find(|w| project::same_path(&w.path, wanted)) {
                    return Ok(w.path);
                }
            }
            // As `Project::from_config` decides it: in no repository, a plain folder.
            Err(_) if project::same_path(&p.path, wanted) && matches!(git::in_repository(&p.path), Ok(false)) => {
                return match reach {
                    Reach::Files => Ok(p.path),
                    Reach::Git => Err(Error::NotFound { message: format!("{path} is not a Git repository") }),
                };
            }
            Err(_) => {}
        }
    }
    Err(Error::NotFound { message: format!("{path} is not a worktree of a project on this Host") })
}

/// The app's project row, field for field. Paths stay the Host's own.
pub fn host_project(p: project::Project) -> HostProject {
    HostProject {
        name: p.name,
        short: p.short,
        path: p.path.to_string_lossy().into_owned(),
        color: p.color,
        agents: p.agents,
        icon: p.icon,
        background: p.background,
        background_opacity: p.background_opacity,
        worktrees: p.worktrees.into_iter().map(host_worktree).collect(),
        kind: Some(match p.kind {
            project::ProjectKind::Git => "git",
            project::ProjectKind::Folder => "folder",
        }.into()),
        default_branch: p.default_branch,
        error: p.error,
        error_kind: p.error_kind.map(|k| k.as_str().into()),
        closed: p.closed,
        fleet: p.fleet,
        changes: p.changes,
        theme: p.theme,
        files: p.files,
    }
}

pub fn host_worktree(w: project::Worktree) -> HostWorktree {
    HostWorktree {
        path: w.path.to_string_lossy().into_owned(),
        branch: w.branch,
        head: w.head,
        is_main: w.is_main,
        locked: w.locked,
        prunable: w.prunable,
    }
}

/// The folder as the Host would add it. Its icon is bytes; the path of the
/// file it came from stays on the Host.
pub fn host_folder(f: config::FolderInfo) -> HostFolder {
    HostFolder {
        root: f.root.map(|r| r.to_string_lossy().into_owned()),
        name: f.name,
        short: f.short,
        // project_config@1 requires a string. An empty color means inherit.
        color: f.color.unwrap_or_default(),
        branch: f.branch,
        worktrees: f.worktrees,
        icon: f.icon,
        error: f.error,
    }
}

pub fn host_diff(d: git::Diff) -> HostDiff {
    HostDiff { text: d.text, truncated: d.truncated, binary: d.binary, untracked: d.untracked }
}

pub fn host_change(c: git::Change) -> HostChange {
    HostChange {
        path: c.path,
        status: match c.status {
            'A' => ChangeStatus::A,
            'D' => ChangeStatus::D,
            'U' => ChangeStatus::U,
            _ => ChangeStatus::M,
        },
        added: c.added,
        removed: c.removed,
        committed: c.committed,
    }
}

pub fn host_listing(l: files::Listing) -> HostListing {
    HostListing {
        entries: l
            .entries
            .into_iter()
            .map(|e| HostEntry {
                name: e.name,
                kind: match e.kind {
                    files::Kind::Dir => EntryKind::Dir,
                    files::Kind::File => EntryKind::File,
                    files::Kind::Link => EntryKind::Link,
                    files::Kind::Other => EntryKind::Other,
                },
            })
            .collect(),
        truncated: l.truncated,
        next: l.next,
    }
}

/// Opens only a path held and checked above. On a headless Host this reports
/// the desktop's own opener error; it never asks the client to open it.
#[cfg(target_os = "macos")]
fn reveal_path(path: &Path) -> anyhow::Result<()> {
    skiff_core::open::launch("open -R", path)
}

#[cfg(target_os = "linux")]
fn reveal_path(path: &Path) -> anyhow::Result<()> {
    skiff_core::open::open_default(path.parent().unwrap_or(path))
}

pub fn host_file(f: files::FileRead) -> HostFile {
    HostFile {
        content: match f.content {
            files::Content::Text => FileContent::Text,
            files::Content::Image => FileContent::Image,
            files::Content::Binary => FileContent::Binary,
            files::Content::Link => FileContent::Link,
        },
        size: f.size,
        mime: f.mime,
        text: f.text,
        bytes: f.bytes,
        truncated: f.truncated,
        target: f.target,
    }
}

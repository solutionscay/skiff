//! Workspaces (`.skiffw`): a view that shows some projects and fleets in the
//! tree. The file names projects by folder and fleets by name, and holds
//! nothing else. `workspace_file.rs` and `workspace/profile` of the desktop
//! app; the file format is the same.
use crate::i18n;
use std::path::{Path, PathBuf};
use tokio::sync::oneshot;

use gpui::{
    AnyElement, AppContext, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window,
    base::{Button, Checkbox, CheckboxIndicator, CheckboxState},
    div,
    prelude::FluentBuilder,
    px, rgb, svg,
};
use skiff_core::project::Project;

use crate::{
    Workspace, icons,
    inputs::Look,
    prompt::{stop, stop_with_keys},
    ui::{Act, Entry, Item, item},
};

pub const EXT: &str = "skiffw";
/// The name field of the workspace dialog.
pub const NAME: &str = "workspace.name";
/// The search field of the workspace dialog.
pub const SEARCH: &str = "workspace.search";

/// The profile of a workspace file. Lists are kept in file order.
#[derive(Clone, Default, PartialEq)]
pub struct Profile {
    /// Project folders, absolute.
    pub projects: Vec<String>,
    /// Fleet names.
    pub fleets: Vec<String>,
    pub folded_projects: Vec<String>,
    pub folded_fleets: Vec<String>,
    pub selected: Option<String>,
}

impl Profile {
    fn shows(&self, p: &Project) -> bool {
        self.projects.contains(&folder(p))
            || p.fleet.as_ref().is_some_and(|f| self.fleets.contains(f))
    }

    /// Keep the view of missing references and projects still in by fleet.
    fn prune_view(&mut self, before: &[Project]) {
        let left: Vec<_> = before
            .iter()
            .filter(|p| !self.shows(p))
            .map(folder)
            .collect();
        self.folded_projects.retain(|p| !left.contains(p));
        if self.selected.as_ref().is_some_and(|p| left.contains(p)) {
            self.selected = None;
        }
    }
}

/// The open workspace: its file and what the file says.
pub struct Doc {
    pub path: PathBuf,
    pub profile: Profile,
    /// The last profile read or queued. A change from it needs another save.
    pub written: Profile,
    /// The file's revision when last read or written.
    pub revision: Option<String>,
    /// The file is gone or cannot be read. Changes wait until it is saved again.
    pub missing: bool,
    /// The last save failed with this error. The next change tries again.
    pub failed: Option<String>,
    pending: Option<oneshot::Receiver<Receipt>>,
    // A read can apply only to the document and save generation that started it.
    poll: std::rc::Rc<()>,
}

/// The New and Edit dialog: the fleets and project folders that are checked.
pub struct Editing {
    pub new: bool,
    pub fleets: Vec<String>,
    pub projects: Vec<String>,
    pub error: Option<String>,
    saving: Option<std::rc::Rc<Submission>>,
}

struct Submission {
    target: PathBuf,
    old: Option<PathBuf>,
    completion: std::cell::Cell<Option<oneshot::Receiver<Receipt>>>,
}

/// The stop of the Select all box, and the first part of a Remove button's.
const BOX_ALL: &str = "ws-all";
const REMOVE: &str = "ws-rm:";

/// The stop of the Remove button of a reference that is not found.
fn remove_id(fleet: bool, reference: &str) -> String {
    format!("{REMOVE}{}:{reference}", if fleet { "f" } else { "p" })
}

/// The rows of the dialog that the search shows, as indices into the
/// projects: the projects in no fleet, then each fleet with its projects.
/// `whole`: the fleet's name matches, so all its projects show.
#[derive(Debug, Default, PartialEq)]
struct Shown {
    loose: Vec<usize>,
    fleets: Vec<(String, bool, Vec<usize>)>,
}

/// A fleet shows when its name matches, with all its projects, or when a
/// project matches, with only the projects that match. Case is ignored. An
/// empty query shows every row.
fn shown(projects: &[(&str, Option<&str>)], query: &str) -> Shown {
    let q = query.trim().to_lowercase();
    let hit = |name: &str| q.is_empty() || name.to_lowercase().contains(&q);
    let mut out = Shown::default();
    for (i, (name, fleet)) in projects.iter().enumerate() {
        match fleet {
            None if hit(name) => out.loose.push(i),
            None => {}
            Some(f) => {
                if !out.fleets.iter().any(|(x, ..)| x == f) {
                    out.fleets.push(((*f).to_owned(), hit(f), Vec::new()));
                }
                let entry = out.fleets.iter_mut().find(|(x, ..)| x == f).expect("pushed");
                if entry.1 || hit(name) {
                    entry.2.push(i);
                }
            }
        }
    }
    out.fleets.retain(|(_, _, kids)| !kids.is_empty());
    out
}

/// A box of the dialog: Select all, a fleet by name or a project by folder.
enum Check {
    All,
    Fleet(String),
    Project(String),
}

fn trim(p: &str) -> String {
    let t = p.trim().trim_end_matches('/');
    if t.is_empty() { "/".into() } else { t.into() }
}

fn folder(p: &Project) -> String {
    trim(&p.path.display().to_string())
}

/// The workspace's name: its file name without `.skiffw`.
pub fn name_of(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Skiff's own workspace folder, beside its config. New workspaces go here.
pub fn own_dir() -> Result<PathBuf, String> {
    let dir = workspace_dir()?;
    skiff_core::private_file::create_dir_all(&dir).map_err(|e| i18n::fill(i18n::tr("gpui.createFolder"), &[("path", &dir.display().to_string()), ("e", &e.to_string())]))?;
    Ok(dir)
}

fn workspace_dir() -> Result<PathBuf, String> {
    skiff_core::config::config_path()
        .parent()
        .map(|d| d.join("workspaces"))
        .ok_or_else(|| i18n::tr("gpui.noConfig").to_owned())
}

/// The workspace files in Skiff's own folder, by name.
pub fn list() -> Vec<PathBuf> {
    let Ok(dir) = workspace_dir() else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some(EXT))
        .collect();
    out.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    out
}

fn strings(item: Option<&toml_edit::Item>, what: &str) -> Result<Vec<String>, String> {
    let Some(item) = item else {
        return Ok(Vec::new());
    };
    let list = item
        .as_array()
        .ok_or_else(|| i18n::arg("gpui.workspaceList", "what", &what))?;
    list.iter()
        .map(|v| {
            v.as_str().map(str::to_owned).ok_or_else(|| {
                i18n::arg("gpui.workspaceText", "what", &what)
            })
        })
        .collect()
}

fn paths(list: Vec<String>) -> Result<Vec<String>, String> {
    list.into_iter()
        .map(|p| {
            if Path::new(p.trim()).is_absolute() {
                Ok(trim(&p))
            } else {
                Err(i18n::arg("gpui.absolutePath", "p", &p))
            }
        })
        .collect()
}

/// Reads a version 1 file. Unknown keys and any other version are refused,
/// so this client never shows a newer file wrong.
pub fn parse(text: &str) -> Result<Profile, String> {
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| i18n::arg("gpui.invalidWorkspace", "e", &e))?;
    match doc.get("version").map(|v| v.as_integer()) {
        None => return Err(i18n::tr("gpui.noVersion").into()),
        Some(Some(1)) => {}
        Some(Some(v)) => {
            return Err(i18n::arg("gpui.unsupportedVersion", "v", &v));
        }
        Some(None) => return Err(i18n::tr("gpui.badVersion").into()),
    }
    for (key, _) in doc.iter() {
        if !["version", "name", "projects", "fleets", "view"].contains(&key) {
            return Err(i18n::arg("gpui.unknownKey", "key", &key));
        }
    }
    let view = doc.get("view").and_then(|v| v.as_table_like());
    if let Some(view) = view {
        for (key, _) in view.iter() {
            if !["folded_projects", "folded_fleets", "selected"].contains(&key) {
                return Err(i18n::arg("gpui.unknownViewKey", "key", &key));
            }
        }
    }
    let of = |key: &str| view.and_then(|v| v.get(key));
    Ok(Profile {
        projects: paths(strings(doc.get("projects"), "projects")?)?,
        fleets: strings(doc.get("fleets"), "fleets")?,
        folded_projects: paths(strings(of("folded_projects"), "folded_projects")?)?,
        folded_fleets: strings(of("folded_fleets"), "folded_fleets")?,
        selected: of("selected").and_then(|s| s.as_str()).map(trim),
    })
}

/// The file's text. `name`: the file name without `.skiffw`.
pub fn serialize(p: &Profile, name: &str) -> String {
    let list = |items: &[String]| {
        let mut a = toml_edit::Array::new();
        for i in items {
            a.push(i.as_str());
        }
        toml_edit::value(a)
    };
    let mut doc = toml_edit::DocumentMut::new();
    doc["version"] = toml_edit::value(1);
    doc["name"] = toml_edit::value(name);
    doc["projects"] = list(&p.projects);
    doc["fleets"] = list(&p.fleets);
    if !p.folded_projects.is_empty() || !p.folded_fleets.is_empty() || p.selected.is_some() {
        let mut view = toml_edit::Table::new();
        if !p.folded_projects.is_empty() {
            view["folded_projects"] = list(&p.folded_projects);
        }
        if !p.folded_fleets.is_empty() {
            view["folded_fleets"] = list(&p.folded_fleets);
        }
        if let Some(s) = &p.selected {
            view["selected"] = toml_edit::value(s.as_str());
        }
        doc["view"] = toml_edit::Item::Table(view);
    }
    format!("# Skiff workspace. It names projects and fleets; it holds no sessions.\n{doc}")
}

/// What tells an outside change: the length and a hash of the bytes. Only
/// compared within one run.
fn revision(bytes: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    format!("{}-{:016x}", bytes.len(), h.finish())
}

/// The file's revision, `None` when it is not there.
fn current_revision(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(revision(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(i18n::fill(i18n::tr("gpui.readPath"), &[("path", &path.display().to_string()), ("e", &e.to_string())])),
    }
}

fn read(path: &Path) -> Result<(Profile, String), String> {
    let bytes = std::fs::read(path).map_err(|e| i18n::fill(i18n::tr("gpui.readPath"), &[("path", &path.display().to_string()), ("e", &e.to_string())]))?;
    let profile = parse(&String::from_utf8_lossy(&bytes))?;
    Ok((profile, revision(&bytes)))
}

fn changed_on_disk(path: &Path) -> String {
    i18n::fill(i18n::local(
        "{path} changed on disk",
        "{path} cambió en el disco",
        "磁盘上的 {path} 已更改",
    ), &[("path", &path.display().to_string())])
}

fn save_error(path: &Path, e: std::io::Error) -> String {
    i18n::fill(
        i18n::tr("gpui.savePath"),
        &[("path", &path.display().to_string()), ("e", &e.to_string())],
    )
}

fn lock_workspace(path: &Path) -> Result<std::fs::File, String> {
    if path.extension().and_then(|e| e.to_str()) != Some(EXT) {
        return Err(i18n::arg("gpui.workspaceExtension", "EXT", &EXT));
    }
    let lock = skiff_core::private_file::open_lock(&path.with_extension("skiffw.lock"))
        .map_err(|e| save_error(path, e))?;
    lock.lock().map_err(|e| save_error(path, e))?;
    Ok(lock)
}

fn validate(path: &Path, expect: Option<&str>) -> Result<(), String> {
    if current_revision(path)?.as_deref() != expect {
        return Err(format!("conflict: {}", changed_on_disk(path)));
    }
    Ok(())
}

// Only called on blocking workers. Lock both names in path order for a rename.
fn write(
    path: &Path,
    profile: &Profile,
    expect: Option<&str>,
    old: Option<&Path>,
) -> Result<String, String> {
    let text = serialize(profile, &name_of(path));
    let (first, second) = match old {
        Some(source) if source < path => (source, Some(path)),
        _ => (path, old),
    };
    let _first = lock_workspace(first)?;
    let _second = second.map(lock_workspace).transpose()?;
    if let Some(source) = old {
        validate(source, expect)?;
    }
    let target = if old.is_some() { None } else { expect };
    validate(path, target)?;
    let tmp = skiff_core::private_file::stage(path, &text).map_err(|e| save_error(path, e))?;
    // External editors need not take our lock.
    validate(path, target)?;
    tmp.persist(path).map_err(|e| save_error(path, e.error))?;
    if let Some(source) = old {
        validate(source, expect)?;
        if expect.is_some() {
            std::fs::remove_file(source).map_err(|e| save_error(source, e))?;
        }
    }
    Ok(revision(text.as_bytes()))
}

struct Receipt {
    revision: Option<String>,
    error: Option<String>,
}

// Each snapshot follows the previous save, even after the view closes.
// A failed write never advances the expected revision.
fn enqueue(
    path: PathBuf,
    profile: Profile,
    revision: Option<String>,
    previous: Option<oneshot::Receiver<Receipt>>,
    old: Option<PathBuf>,
) -> oneshot::Receiver<Receipt> {
    crate::store::DOCUMENTS.with_reply("workspace", move |tx| {
        let revision = match previous {
            Some(prior) => match prior.blocking_recv() {
                Ok(saved) => saved.revision,
                Err(_) => return,
            },
            None => revision,
        };
        let saved = match write(&path, &profile, revision.as_deref(), old.as_deref()) {
            Ok(rev) => Receipt {
                revision: Some(rev),
                error: None,
            },
            Err(e) => Receipt {
                revision,
                error: Some(e),
            },
        };
        if let Err(saved) = tx.send(saved)
            && let Some(error) = saved.error
        {
            eprintln!("skiff-gpui: {error}");
        }
    })
}

enum Disk {
    Missing,
    Unchanged,
    Changed(Profile, String),
    Invalid,
}

fn inspect(path: &Path, expected: Option<&str>) -> Disk {
    let Ok(bytes) = std::fs::read(path) else {
        return Disk::Missing;
    };
    let rev = revision(&bytes);
    if expected == Some(&rev) {
        return Disk::Unchanged;
    }
    match parse(&String::from_utf8_lossy(&bytes)) {
        Ok(profile) => Disk::Changed(profile, rev),
        Err(_) => Disk::Invalid,
    }
}

pub(crate) fn watch(cx: &mut Context<Workspace>) {
    #[cfg(target_os = "linux")]
    crate::updater::schedule(cx);

    // The native menu asks for this list during render, even with no document open.
    cx.spawn(async move |this, cx| {
        #[cfg(target_os = "macos")]
        let mut reminder = false;
        loop {
            let (files, recent_changed) = cx
                .background_executor()
                .spawn(async { (list(), crate::store::refresh()) })
                .await;
            if this
                .update(cx, |view, cx| {
                    #[cfg(target_os = "macos")]
                    {
                        let available = crate::macos_update::update_available();
                        if view.poll_update() || available != reminder {
                            reminder = available;
                            cx.notify();
                        }
                    }
                    if recent_changed || files != view.workspace_files {
                        view.workspace_files = files;
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_secs(2))
                .await;
        }
    })
    .detach();
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(2))
                .await;
            let Ok(request) = this.update(cx, |view, cx| {
                if view.renaming_workspace() {
                    return None;
                }
                let completed = view.collect_save();
                if completed {
                    cx.notify();
                }
                let d = view.workspace.as_ref()?;
                // Leave a failed save marked until the next poll or edit.
                if d.pending.is_some() || (completed && d.failed.is_some()) {
                    return None;
                }
                let expected = if d.missing { None } else { d.revision.clone() };
                Some((d.poll.clone(), d.path.clone(), expected))
            }) else {
                break;
            };
            let Some((poll, path, expected)) = request else {
                continue;
            };
            let disk = cx
                .background_executor()
                .spawn(async move { inspect(&path, expected.as_deref()) })
                .await;
            if this
                .update(cx, |view, cx| {
                    // A save, rename, Host switch or reopen can supersede this read.
                    if view
                        .workspace
                        .as_ref()
                        .is_some_and(|d| std::rc::Rc::ptr_eq(&poll, &d.poll))
                        && view.apply_disk(disk)
                    {
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

impl Workspace {
    /// The open workspace's name, or "All projects".
    pub fn workspace_name(&self) -> String {
        match &self.workspace {
            Some(d) => name_of(&d.path),
            None => i18n::tr("workspace.allProjects").into(),
        }
    }

    /// The project is in the open workspace, by itself or by its fleet.
    /// Always true in All projects.
    pub fn shows(&self, p: &Project) -> bool {
        self.workspace.as_ref().is_none_or(|d| d.profile.shows(p))
    }

    /// A session outside the workspace keeps a plain row with its project or fleet.
    pub(super) fn outside_workspace<'a>(
        &'a self,
        s: &'a skiff_core::session::SessionInfo,
    ) -> Option<&'a str> {
        self.workspace.as_ref()?;
        if s.coordinator && s.state != skiff_core::session::SessionState::Done {
            return None;
        }
        let project = match Self::skipper_scope(s) {
            Some(scope) => {
                if let Some(fleet) = scope.strip_prefix("fleet:") {
                    let mut members = self
                        .projects
                        .iter()
                        .filter(|p| p.fleet.as_deref() == Some(fleet))
                        .peekable();
                    return (members.peek().is_some() && !members.any(|p| self.shows(p)))
                        .then_some(fleet);
                }
                self.projects.iter().find(|p| p.name == scope)?
            }
            None => &self.projects[self.session_place(s)?.project],
        };
        (!self.shows(project)).then_some(&project.name)
    }

    fn listed(&self, p: &Project) -> bool {
        self.workspace
            .as_ref()
            .is_some_and(|d| d.profile.projects.contains(&folder(p)))
    }

    fn renaming_workspace(&self) -> bool {
        self.editing
            .as_ref()
            .and_then(|e| e.saving.as_ref())
            .is_some_and(|job| job.old.is_some())
    }

    fn workspace_save(&mut self) {
        if self.renaming_workspace() {
            return;
        }
        let Some(d) = &mut self.workspace else { return };
        if d.missing || d.profile == d.written && d.failed.is_none() {
            return;
        }
        d.poll = Default::default();
        d.pending = Some(enqueue(
            d.path.clone(),
            d.profile.clone(),
            d.revision.clone(),
            d.pending.take(),
            None,
        ));
        d.written = d.profile.clone();
    }

    fn workspace_edit(&mut self, change: impl FnOnce(&mut Profile)) {
        self.collect_save();
        if let Some(d) = &mut self.workspace {
            change(&mut d.profile);
            self.workspace_save();
        }
    }

    /// Only consume a ready receipt. The writer validates edits under the lock.
    fn collect_save(&mut self) -> bool {
        let Some(d) = &mut self.workspace else { return false };
        if let Some(pending) = &mut d.pending {
            let saved = match pending.try_recv() {
                Ok(saved) => saved,
                Err(oneshot::error::TryRecvError::Empty) => return false,
                Err(e) => Receipt {
                    revision: d.revision.clone(),
                    error: Some(e.to_string()),
                },
            };
            d.pending = None;
            d.revision = saved.revision;
            if let Some(e) = saved.error {
                if e.starts_with("conflict:") || d.failed.as_deref().is_none_or(str::is_empty) {
                    self.error = Some(i18n::fill(
                        i18n::tr("workspace.cannotSave"),
                        &[
                            ("name", &name_of(&d.path)),
                            ("error", e.trim_start_matches("conflict: ")),
                        ],
                    ));
                }
                if !e.starts_with("conflict:") {
                    d.failed = Some(e);
                    return true;
                }
            }
            d.failed = None;
            return true;
        }
        false
    }

    fn apply_disk(&mut self, disk: Disk) -> bool {
        let Some(d) = &mut self.workspace else { return false };
        let (profile, rev) = match disk {
            Disk::Missing => return !std::mem::replace(&mut d.missing, true),
            Disk::Invalid => return false,
            Disk::Unchanged => {
                if d.failed.is_some() {
                    self.workspace_save();
                }
                return false;
            }
            Disk::Changed(profile, rev) => (profile, rev),
        };
        // The file wins a revision conflict. Never retry against its new
        // revision with a snapshot from before the conflict.
        d.profile = profile.clone();
        d.written = profile;
        d.revision = Some(rev);
        d.missing = false;
        d.failed = None;
        self.workspace_view();
        true
    }

    /// The file was gone: write the workspace to it again.
    pub fn save_again(&mut self) {
        let Some(d) = &mut self.workspace else { return };
        d.missing = false;
        d.revision = None;
        d.written = Profile::default();
        d.failed = Some(String::new());
        self.workspace_save();
    }

    /// The file's folds and pick are this view's.
    fn workspace_view(&mut self) {
        let Some(d) = &self.workspace else { return };
        let profile = d.profile.clone();
        for p in &self.projects {
            let key = format!("project:{}", p.name);
            if profile.folded_projects.contains(&folder(p)) {
                self.folds.insert(key);
            } else {
                self.folds.remove(&key);
            }
        }
        self.folds.retain(|k| !k.starts_with("fleet:"));
        for f in &profile.folded_fleets {
            self.folds.insert(format!("fleet:{f}"));
        }
        // The last project picked here, else one the workspace shows.
        let picked = profile
            .selected
            .as_ref()
            .and_then(|s| self.projects.iter().find(|p| folder(p) == *s))
            .filter(|p| self.shows(p))
            .map(|p| p.name.clone());
        let gone = self
            .current_project()
            .is_none_or(|i| !self.shows(&self.projects[i]));
        if let Some(name) = picked.filter(|_| gone || self.workspace_fresh) {
            self.selected_project = Some(name);
        } else if gone {
            self.selected_project = self
                .projects
                .iter()
                .find(|p| self.shows(p))
                .map(|p| p.name.clone());
        }
        self.workspace_fresh = false;
        self.workspace_pick = self.selected_project.clone();
    }

    /// Each frame: a fold or a pick made in the workspace goes to its file.
    pub fn workspace_sync(&mut self) {
        if self.renaming_workspace() {
            return;
        }
        let Some(d) = &self.workspace else { return };
        if d.missing {
            return;
        }
        // A reference this view does not show keeps its place in the file.
        let known: Vec<String> = self
            .projects
            .iter()
            .filter(|p| self.shows(p))
            .map(folder)
            .collect();
        let mut projects: Vec<String> = d
            .profile
            .folded_projects
            .iter()
            .filter(|x| !known.contains(x))
            .cloned()
            .collect();
        projects.extend(
            self.projects
                .iter()
                .filter(|p| self.shows(p) && self.folds.contains(&format!("project:{}", p.name)))
                .map(folder),
        );
        let mut fleets: Vec<String> = self
            .folds
            .iter()
            .filter_map(|k| k.strip_prefix("fleet:"))
            .map(str::to_owned)
            .collect();
        fleets.sort();
        // A pick the person made since the file was read is saved. The
        // project that shows when the workspace opens is not.
        let picked = self.selected_project != self.workspace_pick;
        let selected = self
            .current_project()
            .map(|i| &self.projects[i])
            .filter(|p| picked && self.shows(p))
            .map(folder)
            .or_else(|| d.profile.selected.clone());
        let same = |a: &[String], b: &[String]| {
            let (mut a, mut b) = (a.to_vec(), b.to_vec());
            a.sort();
            b.sort();
            a == b
        };
        if same(&projects, &d.profile.folded_projects)
            && same(&fleets, &d.profile.folded_fleets)
            && selected == d.profile.selected
        {
            return;
        }
        // The worker checks the revision under the lock. On conflict the
        // next disk check restores the other writer's folds and pick.
        if let Some(d) = &mut self.workspace {
            d.profile.folded_projects = projects;
            d.profile.folded_fleets = fleets;
            d.profile.selected = selected;
        }
        self.workspace_pick = self.selected_project.clone();
        self.workspace_save();
    }

    /// The references with nothing to point at: a fleet (true) or a project
    /// folder, and why. They stay in the file until the person removes them.
    pub fn workspace_missing(&self) -> Vec<(bool, String, String)> {
        let Some(d) = &self.workspace else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for path in &d.profile.projects {
            if self.projects.iter().any(|p| folder(p) == *path) {
                continue;
            }
            let why = match self.closed.iter().find(|p| folder(p) == *path) {
                Some(p) => i18n::arg("workspace.whyClosed", "name", &p.name),
                None => i18n::tr("workspace.whyNoProject").to_owned(),
            };
            out.push((false, path.clone(), why));
        }
        for f in &d.profile.fleets {
            if !self.projects.iter().any(|p| p.fleet.as_ref() == Some(f)) {
                out.push((true, f.clone(), i18n::tr("workspace.whyNoFleet").to_owned()));
            }
        }
        out
    }

    /// The one short mark beside the workspace's name: what needs a look
    /// first. True: a warning, for a file that is gone or a save that failed.
    pub fn workspace_mark(&self, missing: usize) -> Option<(String, bool)> {
        let d = self.workspace.as_ref()?;
        if d.missing {
            return Some((i18n::tr("workspace.fileMissing").into(), true));
        }
        if d.failed.is_some() {
            return Some((i18n::tr("workspace.markNotSaved").into(), true));
        }
        match missing {
            0 => None,
            n => Some((i18n::tn("workspace.markNotFound", n as usize, &[]), false)),
        }
    }

    /// The first local inventory supplies the projects for the saved view.
    /// An explicit open or close drops the task before it can replace a new choice.
    pub(crate) fn restore_workspace(&mut self, needs_pick: bool, cx: &mut Context<Self>) {
        self.workspace_restored = true;
        let route = self.hosts.generation;
        let fallback = self.selected_project.clone();
        let task = cx.background_spawn(async {
            let path = PathBuf::from(crate::store::get("workspace")?);
            let result = read(&path);
            Some((path, result))
        });
        self.workspace_restore = Some(Self::window_task(cx, task, move |view, saved, cx| {
            let Some((path, result)) = saved else { return };
            view.with_host(route, |view| {
                let pick = needs_pick && view.selected_project == fallback;
                view.apply_workspace(&path, result, true, pick);
                cx.notify();
            });
        }));
    }

    pub fn open_workspace(&mut self, path: &Path) {
        if self.local_only(i18n::tr("workspace.headList")) {
            return;
        }
        self.workspace_restore = None;
        self.workspace_restored = true;
        if self.workspace.as_ref().is_none_or(|d| d.path != path) {
            self.apply_workspace(path, read(path), false, true);
        }
    }

    fn apply_workspace(
        &mut self,
        path: &Path,
        result: Result<(Profile, String), String>,
        restoring: bool,
        pick: bool,
    ) {
        match result {
            Err(e) => {
                let key = if restoring { "workspace.cannotOpenStart" } else { "workspace.cannotOpen" };
                let message = i18n::arg(key, "error", &e);
                if restoring {
                    crate::store::queue("workspace".into(), None);
                }
                self.failed_recent = crate::store::lines("workspaces_recent")
                    .unwrap_or_default()
                    .into_iter()
                    .find(|r| Path::new(r) == path)
                    .map(|r| (message.clone(), r));
                self.error = Some(message);
            }
            Ok((profile, rev)) => {
                self.workspace = Some(Doc {
                    path: path.to_owned(),
                    written: profile.clone(),
                    profile,
                    revision: Some(rev),
                    missing: false,
                    failed: None,
                    pending: None,
                    poll: Default::default(),
                });
                self.reset_workspace_scope();
                self.workspace_fresh = pick;
                self.workspace_view();
                let own = path.display().to_string();
                crate::store::queue("workspace".into(), Some(own.clone()));
                crate::store::recent(own, true);
            }
        }
    }

    pub fn dismiss_fault(&mut self, forget: bool) {
        if let Some((message, path)) = self.failed_recent.take()
            && forget
            && self.error.as_ref() == Some(&message)
        {
            crate::store::recent(path, false);
        }
        self.tool_fault = None;
        self.error = None;
    }

    /// A palette pick lands on a tree row of the project. The Tree tab shows.
    /// A project outside the open workspace opens the first workspace that
    /// shows it, else All projects. No workspace file changes its project list.
    pub fn land_on_project_row(&mut self, p: &Project, key: String) {
        self.set_skippers_view(false);
        if !self.shows(p) {
            let other = self
                .workspace_paths()
                .into_iter()
                .find(|path| read(path).is_ok_and(|(profile, _)| profile.shows(p)));
            match other {
                Some(path) => self.open_workspace(&path),
                None => self.close_workspace(),
            }
            // A workspace that cannot open leaves the project hidden.
            if !self.shows(p) {
                self.close_workspace();
            }
        }
        self.folds.remove(&format!("project:{}", p.name));
        self.selected_project = Some(p.name.clone());
        self.tree_selection = Default::default();
        self.current = Some(key);
        self.keys = crate::Keys::Tree;
        self.tree_selection.reveal.set(true);
    }

    /// Show all projects: the workspace closes.
    pub fn close_workspace(&mut self) {
        if !self.remote() && self.workspace_restore.take().is_some() && self.workspace.is_none() {
            crate::store::queue("workspace".into(), None);
        }
        if self.workspace.is_none() {
            return;
        }
        self.workspace = None;
        self.reset_workspace_scope();
        crate::store::queue("workspace".into(), None);
    }

    /// Puts a project or a fleet in the open workspace, or takes it out, and saves it.
    pub fn set_included(&mut self, fleet: bool, reference: &str, on: bool) {
        let reference = if fleet {
            reference.to_owned()
        } else {
            trim(reference)
        };
        let before: Vec<_> = self
            .projects
            .iter()
            .filter(|p| self.shows(p))
            .cloned()
            .collect();
        self.workspace_edit(|profile| {
            let list = if fleet {
                &mut profile.fleets
            } else {
                &mut profile.projects
            };
            list.retain(|x| *x != reference);
            if on {
                list.push(reference.clone());
            }
            if fleet && !on {
                profile.folded_fleets.retain(|x| *x != reference);
            }
            if !on {
                profile.prune_view(&before);
            }
        });
        if !on {
            self.workspace_view();
        }
    }

    /// Compare with the previous open and closed folders on this Host.
    /// The first project list arrives before workspace restoration.
    pub fn include_new_projects(&mut self, projects: &[Project]) {
        if !self.workspace_restored || self.workspace.is_none() || self.hosts.background {
            return;
        }
        let known: std::collections::HashSet<_> = self
            .projects
            .iter()
            .chain(&self.closed)
            .map(folder)
            .collect();
        let added: Vec<_> = projects
            .iter()
            .filter(|p| !self.shows(p))
            .map(folder)
            .filter(|path| !known.contains(path))
            .collect();
        if !added.is_empty() {
            self.workspace_edit(|profile| {
                for path in &added {
                    if !profile.projects.contains(path) {
                        profile.projects.push(path.clone());
                    }
                }
            });
        }
    }

    /// A project Skiff just added: in a workspace, it goes in too, so it shows where the person added it.
    pub fn include_added(&mut self, name: &str) {
        let Some(p) = self.projects.iter().find(|p| p.name == name) else {
            return;
        };
        if self.workspace.is_some() && !self.shows(p) {
            let path = folder(p);
            self.set_included(false, &path, true);
        }
    }

    /// A project that goes to a fleet the workspace does not name, or to
    /// none, stays in by its folder. Call it before the change.
    pub fn keep_in_view(&mut self, project: &str, fleet: Option<&str>) {
        let Some(p) = self.projects.iter().find(|p| p.name == project) else {
            return;
        };
        let named = fleet.is_some_and(|f| {
            self.workspace
                .as_ref()
                .is_some_and(|d| d.profile.fleets.iter().any(|x| x == f))
        });
        if self.workspace.is_some() && self.shows(p) && !self.listed(p) && !named {
            let path = folder(p);
            self.set_included(false, &path, true);
        }
    }

    /// A renamed fleet stays in the workspace, folded or open as it was.
    pub fn rename_workspace_fleet(&mut self, from: &str, to: &str) {
        let Some(d) = &self.workspace else { return };
        if from == to
            || !d.profile.fleets.iter().any(|f| f == from)
                && !d.profile.folded_fleets.iter().any(|f| f == from)
        {
            return;
        }
        let (from, to) = (from.to_owned(), to.to_owned());
        self.workspace_edit(|profile| {
            for list in [&mut profile.fleets, &mut profile.folded_fleets] {
                for f in list.iter_mut() {
                    if *f == from {
                        *f = to.clone();
                    }
                }
                list.dedup();
            }
        });
    }

    /// The workspace item of a project's menu. None in All projects.
    pub fn project_workspace_item(&self, p: &Project) -> Option<Item> {
        self.workspace.as_ref()?;
        Some(if self.listed(p) {
            item(
                "code-ungroup",
                i18n::tr("workspace.removeProject"),
                None,
                Act::WorkspaceSet(false, folder(p), false),
            )
        } else {
            // In by its fleet only: the fleet's menu takes it out.
            Item {
                disabled: true,
                ..item(
                    "code-ungroup",
                    &i18n::arg("workspace.inByFleet", "fleet", &p.fleet.as_deref().unwrap_or_default()),
                    None,
                    Act::WorkspaceSet(false, folder(p), false),
                )
            }
        })
    }

    /// The workspace item of a fleet's menu. None in All projects.
    pub fn fleet_workspace_item(&self, fleet: &str) -> Option<Item> {
        let d = self.workspace.as_ref()?;
        Some(if d.profile.fleets.iter().any(|f| f == fleet) {
            item(
                "code-ungroup",
                i18n::tr("workspace.removeFleet"),
                None,
                Act::WorkspaceSet(true, fleet.to_owned(), false),
            )
        } else {
            item(
                "indicators-plus",
                i18n::tr("workspace.addFleet"),
                None,
                Act::WorkspaceSet(true, fleet.to_owned(), true),
            )
        })
    }

    /// The status menu and Open recent workspace share one list.
    fn workspace_paths(&self) -> Vec<PathBuf> {
        if self.remote() {
            return Vec::new();
        }
        let mut files = self.workspace_files.clone();
        for path in crate::store::lines("workspaces_recent").unwrap_or_default() {
            let path = PathBuf::from(path);
            if !files.contains(&path) {
                files.push(path);
            }
        }
        if let Some(d) = &self.workspace
            && !files.contains(&d.path)
        {
            files.push(d.path.clone());
        }
        files.sort_by_cached_key(|path| name_of(path).to_lowercase());
        files
    }

    pub fn workspace_entries(&self) -> Vec<Entry> {
        let mut entries: Vec<_> = self
            .workspace_paths()
            .into_iter()
            .map(|path| {
                let mut label = name_of(&path);
                if self.workspace.as_ref().is_some_and(|d| d.path == path) {
                    label.push_str(" (open)");
                }
                Entry::Item(Item {
                    icon: None,
                    ..item("", &label, None, Act::WorkspaceOpen(path))
                })
            })
            .collect();
        if entries.is_empty() {
            entries.push(Entry::Item(Item {
                icon: None,
                disabled: true,
                ..item("", i18n::tr("workspace.noRecent"), None, Act::WorkspaceClose)
            }));
        }
        entries
    }

    pub fn workspace_menu(&mut self, at: gpui::Point<gpui::Pixels>) {
        let open = self.workspace.as_ref();
        let mut entries = Vec::new();
        if open.is_some_and(|d| d.missing) {
            entries.push(Entry::Head(i18n::tr("workspace.fileMissing").into()));
            entries.push(Entry::Item(Item {
                icon: None,
                ..item("", i18n::tr("workspace.saveAgain"), None, Act::WorkspaceSaveAgain)
            }));
            entries.push(Entry::Sep);
        }
        entries.push(Entry::Head(i18n::tr("workspace.headList").into()));
        let choice = |label: &str, current: bool, act| {
            Entry::Item(Item {
                icon: current.then_some("indicators-check"),
                ..item("", label, None, act)
            })
        };
        for path in self.workspace_paths() {
            entries.push(choice(
                &name_of(&path),
                open.is_some_and(|d| d.path == path),
                Act::WorkspaceOpen(path),
            ));
        }
        entries.push(choice(i18n::tr("workspace.allProjects"), open.is_none(), Act::WorkspaceClose));
        entries.push(Entry::Sep);
        if open.is_some() {
            let name = self.workspace_name();
            let lost = self.workspace_missing().len();
            let label = if lost > 0 {
                i18n::tn("workspace.editNamedNotFound", lost, &[("name", &name)])
            } else {
                i18n::arg("workspace.editNamed", "name", name)
            };
            entries.push(Entry::Item(item(
                "tools-pencil",
                &label,
                None,
                Act::WorkspaceEdit,
            )));
        }
        entries.push(Entry::Item(item(
            "indicators-plus",
            i18n::tr("cmd.newWorkspace"),
            None,
            Act::WorkspaceNew,
        )));
        entries.push(Entry::Item(item(
            "documents-folder-open",
            i18n::tr("cmd.openWorkspace"),
            None,
            Act::WorkspaceChoose,
        )));
        self.open_ctx(i18n::tr("workspace.headList").into(), entries, at, self.project_color(None));
    }

    /// File › Open workspace…: the system's file picker.
    pub fn choose_workspace(&mut self, cx: &mut Context<Self>) {
        if self.local_only(i18n::tr("workspace.headList")) {
            return;
        }
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::tr("workspace.openTitle").into()),
        });
        let route = self.hosts.generation;
        cx.spawn(async move |this, cx| {
            let chosen = paths.await;
            let _ = this.update(cx, |view, cx| {
                if view.hosts.generation != route || view.hosts.down {
                    return;
                }
                match chosen {
                    Ok(Ok(Some(mut picked))) if !picked.is_empty() => {
                        view.open_workspace(&picked.remove(0));
                    }
                    // No file picker on this system: the fault shows.
                    Ok(Err(e)) => view.error = Some(format!("{} {e}", i18n::local("Cannot open the file picker.", "No se puede abrir el selector de archivos.", "无法打开文件选择器。"))),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- The New and Edit dialog ----

    /// New workspace…, and Edit workspace… on the open one.
    pub fn edit_workspace(&mut self, new: bool) {
        if self.local_only(i18n::tr("workspace.headList")) {
            return;
        }
        let base = match (&self.workspace, new) {
            (Some(d), false) => d.profile.clone(),
            (None, false) => return,
            _ => Profile::default(),
        };
        self.ctx = None;
        let name = if new {
            String::new()
        } else {
            self.workspace_name()
        };
        // The name has the keys, selected.
        self.input_open_selected(NAME, &name);
        self.input_put(SEARCH, "");
        self.editing = Some(Editing {
            new,
            fleets: base.fleets,
            projects: base.projects,
            saving: None,
            error: None,
        });
    }

    pub fn close_editing(&mut self) {
        if self.editing.take().is_some() {
            self.inputs_clear(NAME);
            self.inputs_clear(SEARCH);
            if self.input_focused(NAME) || self.input_focused(SEARCH) {
                self.input_focus = None;
            }
        }
    }

    /// Done: New creates the workspace and opens it. Edit renames it and
    /// changes it. Each is saved at once. A fault stays in the dialog.
    pub fn submit_editing(&mut self) {
        let name = self.input_text(NAME).trim().to_owned();
        let missing = self.workspace_missing();
        let before: Vec<_> = self
            .projects
            .iter()
            .filter(|p| self.shows(p))
            .cloned()
            .collect();
        let Some(e) = &mut self.editing else { return };
        if e.saving.is_some() {
            return;
        }
        if name.is_empty() || name.contains(['/', '\\']) {
            e.error = Some(i18n::tr("workspace.nameEmpty").into());
            // The name takes the keys for the text.
            self.input_focus = Some(NAME.to_owned());
            return;
        }
        let dir = match (&self.workspace, e.new) {
            (Some(d), false) => d
                .path
                .parent()
                .map(Path::to_path_buf)
                .ok_or_else(String::new),
            _ => own_dir(),
        };
        let dir = match dir {
            Ok(d) => d,
            Err(err) => {
                e.error = Some(err);
                return;
            }
        };
        let target = dir.join(format!("{name}.{EXT}"));
        let old = self
            .workspace
            .as_ref()
            .filter(|_| !e.new)
            .map(|d| d.path.clone());
        if target.exists() && old.as_ref() != Some(&target) {
            e.error = Some(i18n::arg("workspace.nameTaken", "name", &name));
            self.input_focus = Some(NAME.to_owned());
            return;
        }
        let (fleets, projects) = (e.fleets.clone(), e.projects.clone());
        // A reference that Remove took out takes its fold and pick with it.
        let removed: Vec<(bool, String)> = if e.new {
            Vec::new()
        } else {
            missing
                .into_iter()
                .filter(|(fleet, r, _)| !(if *fleet { &fleets } else { &projects }).contains(r))
                .map(|(fleet, r, _)| (fleet, r))
                .collect()
        };
        let gone = removed.clone();
        let apply = move |profile: &mut Profile| {
            profile.fleets = fleets.clone();
            profile.projects = projects.clone();
            profile.prune_view(&before);
            for (fleet, r) in &gone {
                if *fleet {
                    profile.folded_fleets.retain(|x| x != r);
                } else {
                    profile.folded_projects.retain(|x| x != r);
                    if profile.selected.as_ref() == Some(r) {
                        profile.selected = None;
                    }
                }
            }
        };
        // The same file uses the open document’s save queue.
        if old.as_ref() == Some(&target) {
            for (fleet, r) in &removed {
                if *fleet {
                    self.folds.remove(&format!("fleet:{r}"));
                }
            }
            self.workspace_edit(apply);
            self.workspace_view();
            return self.close_editing();
        }
        // A rename follows any queued edits to the source file.
        let (mut profile, revision, previous) = match (&mut self.workspace, e.new) {
            (Some(d), false) => {
                d.poll = Default::default();
                (d.profile.clone(), d.revision.clone(), d.pending.take())
            }
            _ => (Profile::default(), None, None),
        };
        apply(&mut profile);
        let completion = enqueue(target.clone(), profile, revision, previous, old.clone());
        e.saving = Some(std::rc::Rc::new(Submission {
            target,
            old,
            completion: std::cell::Cell::new(Some(completion)),
        }));
    }

    fn finish_submission(
        &mut self,
        job: &Submission,
        result: Result<Receipt, oneshot::error::RecvError>,
        opened: Option<Result<(Profile, String), String>>,
    ) {
        let Some(e) = &mut self.editing else { return };
        if !e
            .saving
            .as_deref()
            .is_some_and(|active| std::ptr::eq(active, job))
        {
            return;
        }
        e.saving = None;
        match result {
            Err(err) => {
                e.error = Some(err.to_string());
                return;
            }
            Ok(saved) if saved.error.is_some() => {
                if let Some(d) = &mut self.workspace
                    && Some(&d.path) == job.old.as_ref()
                {
                    d.revision = saved.revision;
                }
                e.error = saved
                    .error
                    .map(|err| err.trim_start_matches("conflict: ").to_owned());
                return;
            }
            Ok(_) => {}
        }
        if let Some(old) = &job.old {
            let was = old.display().to_string();
            crate::store::recent(was, false);
        }
        self.close_editing();
        self.workspace_restore = None;
        self.workspace_restored = true;
        if let Some(result) = opened {
            self.apply_workspace(&job.target, result, false, true);
        }
    }

    /// The rows that the search shows.
    fn editing_shown(&self) -> Shown {
        let pairs: Vec<(&str, Option<&str>)> = self
            .projects
            .iter()
            .map(|p| (p.name.as_str(), p.fleet.as_deref()))
            .collect();
        shown(&pairs, self.input_text(SEARCH))
    }

    /// The search has text.
    fn editing_filtered(&self) -> bool {
        !self.input_text(SEARCH).trim().is_empty()
    }

    /// What Select all changes, as (fleet, reference): each shown project in
    /// no fleet, each fleet whose name matches, and the shown projects of a
    /// fleet that shows in part. `covered`: a fleet that shows in part is
    /// checked, so its shown projects cannot change.
    fn editing_targets(&self, rows: &Shown) -> (Vec<(bool, String)>, bool) {
        let Some(e) = &self.editing else {
            return (Vec::new(), false);
        };
        let mut targets: Vec<(bool, String)> = rows
            .loose
            .iter()
            .map(|&i| (false, folder(&self.projects[i])))
            .collect();
        let mut covered = false;
        for (f, whole, kids) in &rows.fleets {
            if *whole {
                targets.push((true, f.clone()));
            } else if e.fleets.contains(f) {
                covered = true;
            } else {
                targets.extend(kids.iter().map(|&i| (false, folder(&self.projects[i]))));
            }
        }
        (targets, covered)
    }

    /// Select all: every shown row, or none of them. A checked project that
    /// the search hides stays checked.
    fn select_all_editing(&mut self) {
        let all = self.editing_all() == CheckboxState::Checked;
        let rows = self.editing_shown();
        let (targets, _) = self.editing_targets(&rows);
        // A fleet's own projects, listed alone, go with the fleet.
        let within: Vec<String> = rows
            .fleets
            .iter()
            .filter(|(_, whole, _)| *whole)
            .flat_map(|(_, _, kids)| kids.iter().map(|&i| folder(&self.projects[i])))
            .collect();
        let Some(e) = &mut self.editing else { return };
        for (fleet, reference) in targets {
            let list = if fleet {
                &mut e.fleets
            } else {
                &mut e.projects
            };
            if all {
                list.retain(|x| *x != reference);
            } else if !list.contains(&reference) {
                list.push(reference);
            }
        }
        if all {
            e.projects.retain(|x| !within.contains(x));
        }
    }

    /// The Select all box: checked with every shown row checked, mixed with
    /// some shown box checked.
    fn editing_all(&self) -> CheckboxState {
        let Some(e) = &self.editing else {
            return CheckboxState::Unchecked;
        };
        let rows = self.editing_shown();
        let (targets, covered) = self.editing_targets(&rows);
        let on = targets
            .iter()
            .filter(|(fleet, r)| {
                if *fleet {
                    e.fleets.contains(r)
                } else {
                    e.projects.contains(r)
                }
            })
            .count();
        let some = on > 0
            || covered
            || rows
                .fleets
                .iter()
                .flat_map(|(_, _, kids)| kids)
                .any(|&i| e.projects.contains(&folder(&self.projects[i])));
        if !targets.is_empty() && on == targets.len() {
            CheckboxState::Checked
        } else if some {
            CheckboxState::Indeterminate
        } else {
            CheckboxState::Unchecked
        }
    }

    /// The open projects in the workspace: listed alone or in a checked fleet.
    fn editing_count(&self) -> usize {
        let Some(e) = &self.editing else { return 0 };
        self.projects
            .iter()
            .filter(|p| {
                e.projects.contains(&folder(p))
                    || p.fleet.as_ref().is_some_and(|f| e.fleets.contains(f))
            })
            .count()
    }

    fn toggle_editing(&mut self, fleet: bool, reference: &str) {
        let Some(e) = &mut self.editing else { return };
        let list = if fleet {
            &mut e.fleets
        } else {
            &mut e.projects
        };
        match list.iter().position(|x| x == reference) {
            Some(i) => {
                list.remove(i);
            }
            None => list.push(reference.to_owned()),
        }
    }

    /// A press on a box of the dialog.
    fn check_editing(&mut self, target: &Check) {
        if let Some(e) = &mut self.editing {
            e.error = None;
        }
        match target {
            Check::All => self.select_all_editing(),
            Check::Fleet(f) => self.toggle_editing(true, f),
            Check::Project(path) => self.toggle_editing(false, path),
        }
    }

    /// The boxes that can change, in the dialog's order: Select all, the
    /// shown projects in no fleet, then each shown fleet and its shown
    /// projects that it does not cover.
    fn editing_boxes(&self) -> Vec<String> {
        let Some(e) = &self.editing else {
            return Vec::new();
        };
        if self.projects.is_empty() {
            return Vec::new();
        }
        let rows = self.editing_shown();
        let mut ids = vec![BOX_ALL.to_owned()];
        ids.extend(
            rows.loose
                .iter()
                .map(|&i| format!("ws-p:{}", self.projects[i].name)),
        );
        for (f, _, kids) in &rows.fleets {
            ids.push(format!("ws-f:{f}"));
            if !e.fleets.contains(f) {
                ids.extend(kids.iter().map(|&i| format!("ws-p:{}", self.projects[i].name)));
            }
        }
        ids
    }

    /// Up and Down step through the boxes that can change, from a box.
    /// False: no box has the keys.
    pub(crate) fn editing_step(
        &mut self,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let boxes = self.editing_boxes();
        let Some(now) = stop_with_keys(window).and_then(|n| boxes.iter().position(|b| *b == n))
        else {
            return false;
        };
        let n = boxes.len();
        let next = if back {
            (now + n - 1) % n
        } else {
            (now + 1) % n
        };
        stop(&boxes[next], cx).focus(window, cx);
        true
    }

    /// Down from the search gives the keys to Select all.
    pub(crate) fn editing_search_down(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.input_focused(SEARCH) || self.projects.is_empty() {
            return false;
        }
        self.input_focus = None;
        stop(BOX_ALL, cx).focus(window, cx);
        true
    }

    /// The references that are not found and that the dialog still holds.
    fn editing_lost(&self) -> Vec<(bool, String, String)> {
        let Some(e) = self.editing.as_ref().filter(|e| !e.new) else {
            return Vec::new();
        };
        self.workspace_missing()
            .into_iter()
            .filter(|(fleet, reference, _)| {
                if *fleet {
                    e.fleets.contains(reference)
                } else {
                    e.projects.contains(reference)
                }
            })
            .collect()
    }

    /// Remove takes a reference out. The keys go to the next row's Remove,
    /// else to the one before, else to Done.
    fn editing_remove(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<(String, bool, String)> = self
            .editing_lost()
            .into_iter()
            .map(|(fleet, reference, _)| (remove_id(fleet, &reference), fleet, reference))
            .collect();
        let Some(at) = ids.iter().position(|(x, ..)| x == id) else {
            return;
        };
        let (_, fleet, gone) = &ids[at];
        if let Some(e) = &mut self.editing {
            let list = if *fleet {
                &mut e.fleets
            } else {
                &mut e.projects
            };
            list.retain(|x| x != gone);
        }
        let next = ids
            .get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|i| ids.get(i)))
            .map_or(crate::prompt::ACT, |(x, ..)| x.as_str());
        stop(next, cx).focus(window, cx);
    }

    /// Enter in the dialog: the name and Done run it. A Remove button takes
    /// its own Enter. A box does nothing with it.
    pub(crate) fn editing_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match stop_with_keys(window) {
            Some(id) if id.starts_with(REMOVE) => self.editing_remove(&id, window, cx),
            Some(id) if id == crate::prompt::ACT => self.submit_editing(),
            Some(_) => {}
            None if self.input_focused(NAME) => self.submit_editing(),
            None => {}
        }
    }

    /// `.ws-check`: one box and its name, on the Kit's checkbox. A box that
    /// is `off` shows its state and takes no press and no keys.
    #[allow(clippy::too_many_arguments)]
    fn editing_check(
        &self,
        id: String,
        label: String,
        state: CheckboxState,
        off: bool,
        nested: bool,
        target: Check,
        window: &Window,
        cx: &Context<Self>,
    ) -> Checkbox {
        let t = self.tokens;
        let view = cx.entity();
        let keys = stop(&id, cx);
        // The box with the keys shows a line after keyboard use.
        let ring = keys.is_focused(window) && window.last_input_was_keyboard();
        Checkbox::new(SharedString::from(id))
            .state(state)
            .disabled(off)
            .track_focus(&keys)
            .accessibility_label(label.clone())
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(if nested { 44. } else { 20. }))
            .pr(px(20.))
            .text_size(px(13.))
            .text_color(rgb(t.text_2))
            .when(!off, |d| {
                d.cursor_pointer().hover(|s| s.bg(rgb(t.bg_raised)))
            })
            .on_change(move |_, _, _, cx| {
                view.update(cx, |this, cx| {
                    this.check_editing(&target);
                    cx.notify();
                })
            })
            .child(
                CheckboxIndicator::new()
                    .state(state)
                    .disabled(off)
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(if ring { t.text } else { t.rule_strong }))
                    .styles(|s| {
                        let edge = if ring { t.text } else { t.working };
                        s.checked(|s| s.bg(rgb(t.working)).border_color(rgb(edge)))
                            .indeterminate(|s| s.bg(rgb(t.working)).border_color(rgb(edge)))
                            .disabled(|s| s.opacity(0.5))
                    })
                    .when(state == CheckboxState::Checked, |d| {
                        d.child(
                            svg()
                                .path(icons::path("indicators-check"))
                                .size(px(11.))
                                .text_color(rgb(t.bg)),
                        )
                    })
                    .when(state == CheckboxState::Indeterminate, |d| {
                        d.child(div().w(px(8.)).h(px(2.)).bg(rgb(t.bg)))
                    }),
            )
            .child(div().min_w_0().truncate().child(label))
    }

    /// `.ws-sec`: a section head of the dialog.
    fn editing_sec(&self) -> gpui::Div {
        let t = self.tokens;
        div()
            .h(px(28.))
            .flex_none()
            .flex()
            .items_end()
            .px(px(20.))
            .pb(px(4.))
            .border_t_1()
            .border_color(rgb(t.rule))
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(t.text_dim))
    }

    /// One quiet line in place of the rows.
    fn editing_note(&self, words: &str) -> gpui::Div {
        div()
            .flex_none()
            .px(px(20.))
            .py(px(8.))
            .text_size(px(12.))
            .text_color(rgb(self.tokens.text_3))
            .child(words.to_owned())
    }

    /// The search field: a search icon, the Kit input, and Clear while it
    /// has text.
    fn editing_search(&self, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let t = self.tokens;
        let look = Look {
            mono: false,
            size: 13.,
            medium: false,
        };
        let hint = i18n::local("Search projects", "Buscar proyectos", "搜索项目");
        let view = cx.entity();
        div().flex_none().px(px(20.)).pb(px(12.)).child(
            self.field_box("ws-search", SEARCH)
                .gap(px(8.))
                .child(
                    svg()
                        .path(icons::path("search"))
                        .size(px(14.))
                        .flex_none()
                        .text_color(rgb(t.text_3)),
                )
                .child(self.input_el(SEARCH, look, t.text, hint, window, cx))
                .when(!self.input_text(SEARCH).is_empty(), |d| {
                    d.child(
                        self.icon_btn(
                            "ws-search-clear",
                            "x",
                            i18n::local("Clear search", "Borrar búsqueda", "清除搜索"),
                            12.,
                            (20., 20.),
                        )
                        .mr(px(-6.))
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.editing_search_clear();
                                cx.notify();
                            })
                        }),
                    )
                }),
        )
    }

    /// Clear empties the search, and the search keeps the keys.
    pub(crate) fn editing_search_clear(&mut self) {
        self.input_put(SEARCH, "");
        self.input_focus = Some(SEARCH.to_owned());
    }

    pub fn editing_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let e = self.editing.as_ref()?;
        // Submit can come from input blur without a Context. Attach the
        // completion once, on the next frame of this dialog.
        if let Some(job) = &e.saving
            && let Some(done) = job.completion.take()
        {
            let job = job.clone();
            let route = self.hosts.generation;
            cx.spawn(async move |this, cx| {
                let result = done.await;
                let opened = if result.as_ref().is_ok_and(|receipt| receipt.error.is_none()) {
                    let path = job.target.clone();
                    Some(cx.background_executor().spawn(async move { read(&path) }).await)
                } else {
                    None
                };
                let _ = this.update(cx, |view, cx| {
                    view.with_host(route, |view| view.finish_submission(&job, result, opened));
                    cx.notify();
                });
            })
            .detach();
        }
        let on = |checked: bool| {
            if checked {
                CheckboxState::Checked
            } else {
                CheckboxState::Unchecked
            }
        };
        // One tree in the side panel's order: projects in no fleet, then each
        // fleet with its projects under it. The search keeps the rows that match.
        let shown_rows = self.editing_shown();
        let mut rows: Vec<AnyElement> = Vec::new();
        let listed = |p: &Project| e.projects.contains(&folder(p));
        for &i in &shown_rows.loose {
            let p = &self.projects[i];
            rows.push(
                self.editing_check(
                    format!("ws-p:{}", p.name),
                    p.name.clone(),
                    on(listed(p)),
                    false,
                    false,
                    Check::Project(folder(p)),
                    window,
                    cx,
                )
                .into_any_element(),
            );
        }
        for (f, _, shown_kids) in &shown_rows.fleets {
            let whole = e.fleets.contains(f);
            // The fleet's state counts all its projects, also the hidden ones.
            let state = if whole {
                CheckboxState::Checked
            } else if self
                .projects
                .iter()
                .any(|p| p.fleet.as_ref() == Some(f) && listed(p))
            {
                CheckboxState::Indeterminate
            } else {
                CheckboxState::Unchecked
            };
            rows.push(
                self.editing_check(
                    format!("ws-f:{f}"),
                    f.clone(),
                    state,
                    false,
                    false,
                    Check::Fleet(f.clone()),
                    window,
                    cx,
                )
                .into_any_element(),
            );
            for &i in shown_kids {
                let p = &self.projects[i];
                // A checked fleet covers its projects: they show checked and cannot change.
                rows.push(
                    self.editing_check(
                        format!("ws-p:{}", p.name),
                        p.name.clone(),
                        on(whole || listed(p)),
                        whole,
                        true,
                        Check::Project(folder(p)),
                        window,
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        let look = Look {
            mono: true,
            size: 13.,
            medium: false,
        };
        // The head stays in place: the name, the search and Select all. Only
        // the rows under it scroll.
        // `.ws-field`: the name.
        let mut head = div()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w(px(72.))
                            .flex_none()
                            .pl(px(20.))
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .child(i18n::tr("workspace.name")),
                    )
                    .child(
                        self.field_box("ws-name", NAME)
                            .flex_1()
                            .min_w_0()
                            .my(px(12.))
                            .mr(px(20.))
                            .child(self.input_el(NAME, look, t.text, "", window, cx)),
                    ),
            );
        if let Some(err) = &e.error {
            head = head.child(self.dialog_error(err));
        }
        let mut body = div()
            .id("ws-body")
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(rgb(t.rule));
        if self.projects.is_empty() {
            head = head.child(self.editing_sec().child(i18n::tr("workspace.projects")));
            body = body.child(self.editing_note(i18n::tr("workspace.noProjects")));
        } else {
            head = head.child(self.editing_search(window, cx));
            let filtered = self.editing_filtered();
            let label = if filtered {
                i18n::local("Select all shown", "Seleccionar lo mostrado", "全选显示项")
            } else {
                i18n::tr("workspace.selectAll")
            };
            // The Select all head: its box sits in the rows' box column. The
            // count of checked projects sits at its end.
            head = head.child(
                div()
                    .flex_none()
                    .flex()
                    .items_end()
                    .border_t_1()
                    .border_color(rgb(t.rule))
                    .child(
                        self.editing_check(
                            BOX_ALL.into(),
                            label.into(),
                            self.editing_all(),
                            false,
                            false,
                            Check::All,
                            window,
                            cx,
                        )
                        .flex_1()
                        .min_w_0()
                        .items_end()
                        .pb(px(4.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_dim)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .pr(px(20.))
                            .pb(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(t.text_3))
                            .child(i18n::arg("images.selected", "n", self.editing_count())),
                    ),
            );
            // The list keeps its full height while the search filters it, so
            // the dialog does not move under the typing.
            if filtered {
                let full = self.projects.len()
                    + self
                        .projects
                        .iter()
                        .filter_map(|p| p.fleet.as_ref())
                        .collect::<std::collections::HashSet<_>>()
                        .len();
                let lost = self.editing_lost().len();
                let lost_h = if lost == 0 { 0. } else { 28. + 41. * lost as f32 };
                body = body.h(px(28. * full as f32 + lost_h));
            }
            if filtered && rows.is_empty() {
                body = body.child(self.editing_note(i18n::local(
                    "No projects match.",
                    "Ningún proyecto coincide.",
                    "没有匹配的项目。",
                )));
            }
        }
        body = body.children(rows);
        // The references that are not found. Remove takes one out; the others stay in the file.
        let lost = self.editing_lost();
        if !lost.is_empty() {
            body = body.child(self.editing_sec().child(i18n::tr("workspace.notFound")));
            let pressed = crate::tree::rgba_of(t.text, 0.14);
            for (i, (fleet, reference, why)) in lost.into_iter().enumerate() {
                let id = remove_id(fleet, &reference);
                let keys = stop(&id, cx);
                let view = cx.entity();
                // `.ws-missing`
                body = body.child(
                    div()
                        .min_h(px(40.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px(px(20.))
                        .py(px(4.))
                        .border_t_1()
                        .border_color(rgb(t.rule))
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .font_family("JetBrains Mono")
                                        .text_color(rgb(t.text_2))
                                        .child(reference.clone()),
                                )
                                .child(div().truncate().text_color(rgb(t.text_3)).child(why)),
                        )
                        .child(
                            Button::new(("ws-remove", i))
                                .track_focus(&keys)
                                .accessibility_label(i18n::arg("table.removeRow", "id", &reference))
                                .flex_none()
                                .h(px(24.))
                                .px(px(9.))
                                .flex()
                                .items_center()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(gpui::transparent_black())
                                .focus_visible(move |s| s.border_color(rgb(t.text_3)))
                                .bg(t.btn_fill())
                                .cursor_pointer()
                                .text_color(rgb(t.text))
                                .hover(move |s| s.bg(pressed))
                                .child(i18n::tr("workspace.remove"))
                                .on_click(move |_, window, cx| {
                                    view.update(cx, |this, cx| {
                                        this.editing_remove(&id, window, cx);
                                        cx.notify();
                                    })
                                }),
                        ),
                );
            }
        }
        Some(self.dialog_of(
            if e.new {
                i18n::tr("workspace.newTitle").into()
            } else {
                i18n::tr("workspace.editTitle").into()
            },
            560.,
            vec![
                head.into_any_element(),
                crate::prompt::scrolled("ws.body", body, t).into_any_element(),
            ],
            Vec::new(),
            i18n::tr("workspace.done").into(),
            false,
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_shows_a_fleet_whole_or_its_matching_projects() {
        let rows = [
            ("alpha", None),
            ("beta", Some("Tools")),
            ("alpha-kit", Some("Tools")),
            ("gamma", Some("Web")),
        ];
        // A project matches: its fleet shows with only that project.
        let s = shown(&rows, "ALPHA");
        assert_eq!(s.loose, vec![0]);
        assert_eq!(s.fleets, vec![("Tools".to_owned(), false, vec![2])]);
        // The fleet's name matches: all its projects show.
        let s = shown(&rows, "tool");
        assert!(s.loose.is_empty());
        assert_eq!(s.fleets, vec![("Tools".to_owned(), true, vec![1, 2])]);
        assert_eq!(shown(&rows, "zzz"), Shown::default());
    }
}

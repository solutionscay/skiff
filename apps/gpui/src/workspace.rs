//! Workspaces (`.skiffw`): a view that shows some projects and fleets in the
//! tree. The file names projects by folder and fleets by name, and holds
//! nothing else. `workspace_file.rs` and `workspace/profile` of the desktop
//! app; the file format is the same.
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, Point,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb, svg,
};
use skiff_core::project::Project;

use crate::{
    Menu, Workspace,
    field::{Field, Look},
    icons,
    ui::{Act, Entry, Item, item},
};

pub const EXT: &str = "skiffw";
/// The name field of the workspace dialog.
pub const NAME: &str = "workspace.name";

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

/// The open workspace: its file and what the file says.
pub struct Doc {
    pub path: PathBuf,
    pub profile: Profile,
    /// The last save failed with this error.
    pub failed: Option<String>,
}

/// The New and Edit dialog: the fleets and project folders that are checked.
pub struct Editing {
    pub new: bool,
    pub fleets: Vec<String>,
    pub projects: Vec<String>,
    pub error: Option<String>,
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
    let dir = skiff_core::config::config_path()
        .parent()
        .map(|d| d.join("workspaces"))
        .ok_or("Skiff has no config folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    Ok(dir)
}

/// The workspace files in Skiff's own folder, by name.
pub fn list() -> Vec<PathBuf> {
    let Ok(dir) = own_dir() else {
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
        .ok_or_else(|| format!("not a valid workspace file: {what} is not a list"))?;
    list.iter()
        .map(|v| {
            v.as_str().map(str::to_owned).ok_or_else(|| {
                format!("not a valid workspace file: {what} holds a value that is no text")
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
                Err(format!("project \"{p}\" is not an absolute path"))
            }
        })
        .collect()
}

/// Reads a version 1 file. Unknown keys and any other version are refused,
/// so this client never shows a newer file wrong.
pub fn parse(text: &str) -> Result<Profile, String> {
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("not a valid workspace file: {e}"))?;
    match doc.get("version").map(|v| v.as_integer()) {
        None => return Err("not a workspace file: it has no version".into()),
        Some(Some(1)) => {}
        Some(Some(v)) => {
            return Err(format!(
                "workspace file version {v} is not supported. This Skiff reads version 1."
            ));
        }
        Some(None) => return Err("not a workspace file: version is not a number".into()),
    }
    for (key, _) in doc.iter() {
        if !["version", "name", "projects", "fleets", "view"].contains(&key) {
            return Err(format!("not a valid workspace file: unknown key {key}"));
        }
    }
    let view = doc.get("view").and_then(|v| v.as_table_like());
    if let Some(view) = view {
        for (key, _) in view.iter() {
            if !["folded_projects", "folded_fleets", "selected"].contains(&key) {
                return Err(format!(
                    "not a valid workspace file: unknown key view.{key}"
                ));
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

fn write(path: &Path, profile: &Profile) -> Result<(), String> {
    if path.extension().and_then(|e| e.to_str()) != Some(EXT) {
        return Err(format!("a workspace file ends in .{EXT}"));
    }
    let tmp = path.with_extension("skiffw.tmp");
    std::fs::write(&tmp, serialize(profile, &name_of(path)))
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| format!("cannot save {}: {e}", path.display()))
}

impl Workspace {
    /// The open workspace's name, or "All projects".
    pub fn workspace_name(&self) -> String {
        match &self.workspace {
            Some(d) => name_of(&d.path),
            None => "All projects".into(),
        }
    }

    /// The project is in the open workspace, by itself or by its fleet.
    /// Always true in All projects.
    pub fn shows(&self, p: &Project) -> bool {
        let Some(d) = &self.workspace else {
            return true;
        };
        d.profile.projects.contains(&folder(p))
            || p.fleet
                .as_ref()
                .is_some_and(|f| d.profile.fleets.contains(f))
    }

    fn listed(&self, p: &Project) -> bool {
        self.workspace
            .as_ref()
            .is_some_and(|d| d.profile.projects.contains(&folder(p)))
    }

    /// Saves the open workspace after a change. A failure shows, and the next change tries again.
    fn workspace_changed(&mut self) {
        let Some(d) = &mut self.workspace else { return };
        d.failed = write(&d.path, &d.profile).err();
        if let Some(e) = &d.failed {
            self.error = Some(format!("Cannot save {}. {e}", name_of(&d.path)));
        }
    }

    /// Opens a workspace file. A file that cannot be read leaves the view as it is.
    pub fn open_workspace(&mut self, path: &Path) {
        let read = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))
            .and_then(|text| parse(&text));
        match read {
            Err(e) => self.error = Some(format!("Cannot open the workspace. {e}")),
            Ok(profile) => {
                // The file's folds are this view's folds.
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
                    self.folds.insert(crate::fleet::section_key(Some(f)));
                }
                self.workspace = Some(Doc {
                    path: path.to_owned(),
                    profile,
                    failed: None,
                });
                crate::store::set("workspace", Some(&path.display().to_string()));
                let mut recent = crate::store::lines("workspaces_recent").unwrap_or_default();
                let own = path.display().to_string();
                recent.retain(|r| *r != own);
                recent.insert(0, own);
                recent.truncate(8);
                crate::store::set("workspaces_recent", Some(&recent.join("\n")));
                // A project out of the view is not where we are.
                let gone = self
                    .current_project()
                    .is_some_and(|i| !self.shows(&self.projects[i]));
                if gone {
                    self.selected_project = self
                        .projects
                        .iter()
                        .find(|p| self.shows(p))
                        .map(|p| p.name.clone());
                }
            }
        }
    }

    /// Show all projects: the workspace closes.
    pub fn close_workspace(&mut self) {
        self.workspace = None;
        crate::store::set("workspace", None);
    }

    /// Puts a project or a fleet in the open workspace, or takes it out, and saves it.
    pub fn set_included(&mut self, fleet: bool, reference: &str, on: bool) {
        let Some(d) = &mut self.workspace else { return };
        let list = if fleet {
            &mut d.profile.fleets
        } else {
            &mut d.profile.projects
        };
        let reference = if fleet {
            reference.to_owned()
        } else {
            trim(reference)
        };
        list.retain(|x| *x != reference);
        if on {
            list.push(reference.clone());
        }
        if fleet && !on {
            d.profile.folded_fleets.retain(|x| *x != reference);
        }
        self.workspace_changed();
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
        let Some(d) = &mut self.workspace else { return };
        if from == to
            || !d.profile.fleets.iter().any(|f| f == from)
                && !d.profile.folded_fleets.iter().any(|f| f == from)
        {
            return;
        }
        for list in [&mut d.profile.fleets, &mut d.profile.folded_fleets] {
            for f in list.iter_mut() {
                if f == from {
                    *f = to.to_owned();
                }
            }
            list.dedup();
        }
        self.workspace_changed();
    }

    /// The workspace item of a project's menu. None in All projects.
    pub fn project_workspace_item(&self, p: &Project) -> Option<Item> {
        self.workspace.as_ref()?;
        Some(if self.listed(p) {
            item(
                "code-ungroup",
                "Remove from workspace",
                None,
                Act::WorkspaceSet(false, folder(p), false),
            )
        } else {
            // In by its fleet only: the fleet's menu takes it out.
            Item {
                disabled: true,
                ..item(
                    "code-ungroup",
                    &format!(
                        "Remove from workspace (in by fleet {})",
                        p.fleet.as_deref().unwrap_or_default()
                    ),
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
                "Remove fleet from workspace",
                None,
                Act::WorkspaceSet(true, fleet.to_owned(), false),
            )
        } else {
            item(
                "indicators-plus",
                "Add whole fleet to workspace",
                None,
                Act::WorkspaceSet(true, fleet.to_owned(), true),
            )
        })
    }

    /// The + over Projects: in a workspace, the fleets and projects it does
    /// not show yet, then Add project.
    pub fn projects_plus(&mut self, at: Point<Pixels>) {
        let Some(d) = &self.workspace else {
            return self.open_menu(Menu::AddProject, at);
        };
        let mut fleets: Vec<String> = self
            .projects
            .iter()
            .filter_map(|p| p.fleet.clone())
            .filter(|f| !d.profile.fleets.contains(f))
            .collect();
        fleets.dedup();
        let hidden: Vec<&Project> = self.projects.iter().filter(|p| !self.shows(p)).collect();
        let mut entries = Vec::new();
        if !fleets.is_empty() || !hidden.is_empty() {
            entries.push(Entry::Head("ADD TO WORKSPACE".into()));
        }
        let mut seen = Vec::new();
        for f in fleets {
            if seen.contains(&f) {
                continue;
            }
            seen.push(f.clone());
            entries.push(Entry::Item(item(
                "code-group",
                &format!("Fleet {f}"),
                None,
                Act::WorkspaceSet(true, f, true),
            )));
        }
        for p in hidden {
            let label = match &p.fleet {
                Some(f) => format!("{} ({f})", p.name),
                None => p.name.clone(),
            };
            entries.push(Entry::Item(Item {
                icon: None,
                ..item("", &label, None, Act::WorkspaceSet(false, folder(p), true))
            }));
        }
        if !entries.is_empty() {
            entries.push(Entry::Head("SKIFF".into()));
        }
        entries.push(Entry::Item(item(
            "indicators-plus",
            "Add project…",
            None,
            Act::Key("o"),
        )));
        let title = self.workspace_name();
        self.open_ctx(title, entries, at, self.project_color(None));
    }

    /// File › Open recent workspace: the recent files, then Skiff's own.
    pub fn workspace_entries(&self) -> Vec<Entry> {
        let open = self.workspace.as_ref().map(|d| d.path.clone());
        let mut files: Vec<PathBuf> = crate::store::lines("workspaces_recent")
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .collect();
        for f in list() {
            if !files.contains(&f) {
                files.push(f);
            }
        }
        let mut entries: Vec<Entry> = files
            .into_iter()
            .map(|f| {
                let name = name_of(&f);
                let is_open = open.as_ref() == Some(&f);
                Entry::Item(Item {
                    icon: is_open.then_some("indicators-check"),
                    disabled: !f.is_file(),
                    ..item(
                        "",
                        &if is_open {
                            format!("{name} (open)")
                        } else {
                            name
                        },
                        None,
                        Act::WorkspaceOpen(f),
                    )
                })
            })
            .collect();
        if entries.is_empty() {
            entries.push(Entry::Item(Item {
                icon: None,
                disabled: true,
                ..item("", "No recent workspaces", None, Act::WorkspaceClose)
            }));
        }
        entries
    }

    /// File › Open workspace…: the system's file picker.
    pub fn choose_workspace(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open workspace".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = paths.await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(Ok(Some(mut picked))) = chosen
                    && !picked.is_empty()
                {
                    view.open_workspace(&picked.remove(0));
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- The New and Edit dialog ----

    /// New workspace…, and Edit workspace… on the open one.
    pub fn edit_workspace(&mut self, new: bool) {
        let base = match (&self.workspace, new) {
            (Some(d), false) => d.profile.clone(),
            (None, false) => return,
            _ => Profile::default(),
        };
        self.ctx = None;
        self.menu = None;
        let name = if new {
            String::new()
        } else {
            self.workspace_name()
        };
        self.input_open(NAME, Field::new(&name));
        self.editing = Some(Editing {
            new,
            fleets: base.fleets,
            projects: base.projects,
            error: None,
        });
    }

    pub fn close_editing(&mut self) {
        if self.editing.take().is_some() {
            self.inputs_clear(NAME);
            if self.input_focused(NAME) {
                self.input_focus = None;
            }
        }
    }

    /// Done: New creates the workspace and opens it. Edit renames it and
    /// changes it. Each is saved at once. A fault stays in the dialog.
    pub fn submit_editing(&mut self) {
        let name = self.input_text(NAME).trim().to_owned();
        let Some(e) = &mut self.editing else { return };
        if name.is_empty() || name.contains(['/', '\\']) {
            e.error = Some("The name is empty.".into());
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
            e.error = Some(format!("A workspace named {name} exists."));
            return;
        }
        let mut profile = match (&self.workspace, e.new) {
            (Some(d), false) => d.profile.clone(),
            _ => Profile::default(),
        };
        profile.fleets = e.fleets.clone();
        profile.projects = e.projects.clone();
        if let Err(err) = write(&target, &profile) {
            e.error = Some(err);
            return;
        }
        if let Some(old) = old.filter(|o| *o != target) {
            let _ = std::fs::remove_file(old);
        }
        self.close_editing();
        self.open_workspace(&target);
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

    pub fn editing_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let e = self.editing.as_ref()?;
        let check =
            |id: String, label: String, on: bool, nested: bool, fleet: bool, reference: String| {
                div()
                    .id(gpui::SharedString::from(id))
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(if nested { 32. } else { 8. }))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover()))
                    .child(
                        div()
                            .size(px(16.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t.rule_strong))
                            .when(on, |d| {
                                d.bg(rgb(t.working)).child(
                                    svg()
                                        .path(icons::path("indicators-check"))
                                        .size(px(12.))
                                        .text_color(rgb(t.bg)),
                                )
                            }),
                    )
                    .child(div().min_w_0().truncate().text_size(px(13.)).child(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_editing(fleet, &reference);
                        cx.notify();
                    }))
            };
        // One tree in the side panel's order: projects in no fleet, then each
        // fleet with its projects under it.
        let mut rows: Vec<AnyElement> = Vec::new();
        let listed = |p: &Project| e.projects.contains(&folder(p));
        for p in self.projects.iter().filter(|p| p.fleet.is_none()) {
            rows.push(
                check(
                    format!("ws-p:{}", p.name),
                    p.name.clone(),
                    listed(p),
                    false,
                    false,
                    folder(p),
                )
                .into_any_element(),
            );
        }
        let mut fleets: Vec<String> = Vec::new();
        for p in &self.projects {
            if let Some(f) = &p.fleet
                && !fleets.contains(f)
            {
                fleets.push(f.clone());
            }
        }
        for f in fleets {
            let whole = e.fleets.contains(&f);
            rows.push(
                check(
                    format!("ws-f:{f}"),
                    f.clone(),
                    whole,
                    false,
                    true,
                    f.clone(),
                )
                .into_any_element(),
            );
            for p in self
                .projects
                .iter()
                .filter(|p| p.fleet.as_ref() == Some(&f))
            {
                // The fleet covers its projects: the box shows it.
                rows.push(
                    check(
                        format!("ws-p:{}", p.name),
                        p.name.clone(),
                        whole || listed(p),
                        true,
                        false,
                        folder(p),
                    )
                    .into_any_element(),
                );
            }
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .text_color(rgb(t.text_3))
                    .child("No open projects.")
                    .into_any_element(),
            );
        }
        let look = Look {
            mono: false,
            size: 13.,
            medium: false,
        };
        let mut content = vec![
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(13.))
                        .text_color(rgb(t.text_2))
                        .child("Name"),
                )
                .child(
                    div()
                        .id("ws-name")
                        .h(px(36.))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .px(px(12.))
                        .rounded(px(6.))
                        .bg(rgb(t.bg_raised))
                        .border_1()
                        .border_color(rgb(t.rule_strong))
                        .child(self.input_el(NAME, look, t.text, "", window, cx)),
                )
                .into_any_element(),
        ];
        if let Some(err) = &e.error {
            content.push(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(t.error_text))
                    .child(err.clone())
                    .into_any_element(),
            );
        }
        content.push(
            div()
                .id("ws-tree")
                .max_h(px(320.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(t.rule))
                .child(
                    div()
                        .h(px(28.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .bg(rgb(t.head))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_3))
                        .child("Projects"),
                )
                .children(rows)
                .into_any_element(),
        );
        Some(self.dialog(
            if e.new {
                "New workspace".into()
            } else {
                "Edit workspace".into()
            },
            content,
            "Done".into(),
            false,
            cx,
        ))
    }
}

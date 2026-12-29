//! The menus of a project's row and a worktree's row, and what they run:
//! new worktree, the folder, the path, color, theme and initials, close and
//! remove. `workspace/menus.ts`, `menus/worktree.ts` and `projectClose.ts`
//! of the desktop app.
use std::path::{Path, PathBuf};

use gpui::{ClipboardItem, Context, Pixels, Point, Window, point, px};
use skiff_core::{
    group::{Group, Layout, SplitDir},
    project::{Project, ProjectKind, Worktree},
    session::{SessionInfo, SessionState},
};

use crate::{
    Keys, Workspace,
    daemon::Command,
    prompt::{Ask, Prompt},
    tree::bare_worktree,
    ui::{Act, Confirm, CtxMenu, Entry, Item, item},
    worktrees,
};

/// `branchName`: the branch, else the folder for a plain folder, else "(detached)".
pub fn branch_name(w: &Worktree) -> String {
    w.branch.clone().unwrap_or_else(|| {
        if w.head.is_empty() {
            crate::base_name(&w.path)
        } else {
            "(detached)".into()
        }
    })
}

/// The layouts New group offers: a name and its empty panes. Four panes at most.
fn presets() -> Vec<(&'static str, Layout)> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = std::cell::Cell::new(0u32);
    let slot = || {
        n.set(n.get() + 1);
        Layout::Pane {
            session: format!("slot:{stamp:x}{}", n.get()),
        }
    };
    let sp = |dir: SplitDir, a: Layout, b: Layout, ratio: f32| Layout::Split {
        dir,
        ratio,
        a: Box::new(a),
        b: Box::new(b),
    };
    vec![
        ("2 side by side", sp(SplitDir::Row, slot(), slot(), 0.5)),
        ("2 stacked", sp(SplitDir::Col, slot(), slot(), 0.5)),
        (
            "1 left, 2 right",
            sp(
                SplitDir::Row,
                slot(),
                sp(SplitDir::Col, slot(), slot(), 0.5),
                0.5,
            ),
        ),
        (
            "1 over 2",
            sp(
                SplitDir::Col,
                slot(),
                sp(SplitDir::Row, slot(), slot(), 0.5),
                0.5,
            ),
        ),
        (
            "3 side by side",
            sp(
                SplitDir::Row,
                slot(),
                sp(SplitDir::Row, slot(), slot(), 0.5),
                1. / 3.,
            ),
        ),
        (
            "2 by 2",
            sp(
                SplitDir::Col,
                sp(SplitDir::Row, slot(), slot(), 0.5),
                sp(SplitDir::Row, slot(), slot(), 0.5),
                0.5,
            ),
        ),
    ]
}

/// Where a flyout of `menu` opens: beside the lit item, its first item in
/// line with it. With no room on the right of a window `wide`, on the left.
fn beside(menu: &CtxMenu, wide: f32) -> Point<Pixels> {
    let mut y = 0.;
    for e in menu.entries.iter().take(menu.lit) {
        y += match e {
            Entry::Sep => 1.,
            Entry::Head(_) => 28.,
            Entry::Item(i) if menu.shows(i) => 40.,
            Entry::Item(_) => 0.,
        };
    }
    // The window keeps a menu inside its edge.
    let x = f32::from(menu.at.x).min(wide - 328.).max(8.);
    // A flyout of a flyout that opened on the left goes on to the left.
    let leftward = menu
        .parent
        .as_ref()
        .is_some_and(|p| menu.at.x < p.at.x.min(px(wide - 328.)));
    let x = if (leftward || x + 318. + 328. > wide) && x >= 318. {
        x - 318.
    } else {
        x + 318.
    };
    point(px(x), menu.at.y + px(y))
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "session" } else { "sessions" }
}

impl Workspace {
    /// An open project, else a closed one.
    fn project_named(&self, name: &str) -> Option<&Project> {
        self.projects
            .iter()
            .chain(&self.closed)
            .find(|p| p.name == name)
    }

    /// The project of the highlighted row, else the selected project, as
    /// `currentProject` gives it: a session's row has its project selected.
    pub fn key_project(&self) -> Option<String> {
        self.current
            .as_deref()
            .and_then(|row| self.row_project(row))
            .or_else(|| self.selected_project.clone())
    }

    /// `projectMenu`: the project row's menu.
    pub fn project_menu(&mut self, name: &str, at: Point<Pixels>) {
        let Some(p) = self.project_named(name).cloned() else {
            return;
        };
        let locked = self.tree_read_only() || self.remote();
        let wts = worktrees(&p);
        let bare = bare_worktree(&p);
        let off = p.error.is_some() || wts.is_empty() || locked;
        let name = p.name.clone();
        let mut entries = Vec::new();
        // The project's Skipper leads the menu: open it, or start it.
        let carried = bare && !off;
        // With the start choices, the Skipper takes the first digit.
        let lead = self.skipper_start_item(&name).map(|i| Item {
            hint: if carried { "1".into() } else { String::new() },
            key: carried.then_some("1"),
            ..i
        });
        let first = usize::from(carried && lead.is_some());
        entries.extend(lead.map(Entry::Item));
        if !carried {
            entries.extend(self.skipper_stop_item(&name).map(Entry::Item));
            entries.push(Entry::Sep);
        }
        // One worktree: its start choices show here, as on a worktree's +.
        // More: pick the worktree first.
        if let (true, false, Some(w)) = (bare, off, wts.first()) {
            let cwd = w.path.clone();
            entries.extend(self.launch_items(first, |i| Act::StartAt(cwd.clone(), i), false));
            entries.push(Entry::Item(item(
                "code-group",
                "New group",
                None,
                Act::GroupSub(name.clone(), cwd.clone()),
            )));
            entries.push(Entry::Sep);
        } else {
            entries.push(Entry::Item(Item {
                disabled: off,
                ..item(
                    "indicators-plus",
                    "New session",
                    None,
                    Act::ProjectSub(name.clone(), "session"),
                )
            }));
            // New group stands on its own: the worktree, then its layouts.
            entries.push(Entry::Item(Item {
                disabled: off,
                ..item(
                    "code-group",
                    "New group",
                    None,
                    Act::ProjectSub(name.clone(), "group"),
                )
            }));
        }
        // A plain folder has no git: no worktrees.
        if p.kind != ProjectKind::Folder {
            entries.push(Entry::Item(Item {
                disabled: p.error.is_some() || locked,
                ..item(
                    "code-git-branch",
                    "New worktree…",
                    Some("n"),
                    Act::NewWorktree(name.clone()),
                )
            }));
        }
        if carried {
            entries.extend(self.skipper_stop_item(&name).map(Entry::Item));
        }
        entries.push(Entry::Sep);
        entries.push(Entry::Item(item(
            "documents-folder-open",
            "Show in file manager",
            Some("z"),
            Act::Reveal(p.path.clone()),
        )));
        entries.push(Entry::Item(item(
            "code-copy",
            "Copy path",
            Some("y"),
            Act::CopyPath(p.path.clone()),
        )));
        entries.push(Entry::Item(Item {
            disabled: locked,
            ..item(
                "tools-sparkles",
                "Appearance",
                None,
                Act::ProjectSub(name.clone(), "appearance"),
            )
        }));
        // What the project's row shows in the side panel. A check marks what shows.
        entries.push(Entry::Item(Item {
            disabled: locked,
            ..item(
                "layouts-panel-left",
                "Sidebar",
                None,
                Act::ProjectSub(name.clone(), "sidebar"),
            )
        }));
        entries.push(Entry::Sep);
        // Where the project sits: its fleet.
        entries.push(Entry::Item(Item {
            disabled: locked,
            ..item(
                "code-group",
                if p.fleet.is_some() {
                    "Move to fleet…"
                } else {
                    "Add to fleet…"
                },
                None,
                Act::SetFleetAsk(name.clone()),
            )
        }));
        if !locked {
            entries.extend(self.project_workspace_item(&p).map(Entry::Item));
        }
        entries.push(Entry::Item(Item {
            disabled: locked,
            ..item(
                "indicators-minus",
                "Close project",
                None,
                Act::AskCloseProject(name.clone()),
            )
        }));
        entries.push(Entry::Sep);
        entries.push(Entry::Item(Item {
            danger: true,
            disabled: locked,
            ..item(
                "tools-trash-2",
                "Remove project…",
                None,
                Act::AskRemoveProject(name.clone()),
            )
        }));
        self.open_ctx(
            p.path.display().to_string(),
            entries,
            at,
            self.project_color(Some(&p)),
        );
    }

    /// A flyout of the project menu, beside it.
    fn project_sub(&mut self, name: &str, which: &str, from: Option<CtxMenu>, wide: f32) {
        let (Some(p), Some(from)) = (self.project_named(name).cloned(), from) else {
            return;
        };
        let name = p.name.clone();
        let (title, entries) = match which {
            // A closed project: open it again, or remove it.
            "closed" => (
                "Closed project",
                vec![
                    Entry::Item(item(
                        "documents-folder-open",
                        "Open",
                        None,
                        Act::OpenClosed(name.clone()),
                    )),
                    Entry::Item(Item {
                        danger: true,
                        ..item(
                            "tools-trash-2",
                            "Remove…",
                            None,
                            Act::AskRemoveProject(name.clone()),
                        )
                    }),
                ],
            ),
            "sidebar" => (
                "Sidebar",
                // A plain folder has no git: no Changes.
                (p.kind != ProjectKind::Folder)
                    .then(|| {
                        Entry::Item(Item {
                            icon: crate::changes::shows_changes(&p).then_some("indicators-check"),
                            ..item("", "Changes", Some("g"), Act::ToggleChanges(name.clone()))
                        })
                    })
                    .into_iter()
                    .chain([Entry::Item(Item {
                        icon: p.files.then_some("indicators-check"),
                        ..item("", "Files", Some("h"), Act::ToggleFiles(name.clone()))
                    })])
                    .collect(),
            ),
            "group" => (
                "New group",
                worktrees(&p)
                    .into_iter()
                    .map(|w| {
                        Entry::Item(item(
                            "code-git-branch",
                            &branch_name(w),
                            None,
                            Act::GroupSub(name.clone(), w.path.clone()),
                        ))
                    })
                    .collect(),
            ),
            "session" => (
                "New session",
                worktrees(&p)
                    .into_iter()
                    .map(|w| {
                        Entry::Item(item(
                            "code-git-branch",
                            &branch_name(w),
                            None,
                            Act::StartMenu(name.clone(), w.path.clone()),
                        ))
                    })
                    .collect(),
            ),
            _ => (
                "Appearance",
                vec![
                    Entry::Item(item(
                        "tools-sparkles",
                        "Color…",
                        Some("i"),
                        Act::ProjectColor(name.clone()),
                    )),
                    Entry::Item(item(
                        "tools-sparkles",
                        "Project theme…",
                        Some("x"),
                        Act::ProjectTheme(name.clone()),
                    )),
                    Entry::Item(item(
                        "tools-pencil",
                        "Initials…",
                        None,
                        Act::Initials(name.clone()),
                    )),
                    // One place for the project icon: pick a file, detect one, or use letters.
                    Entry::Head("ICON".into()),
                    Entry::Item(item(
                        "documents-folder-open",
                        "Choose file…",
                        None,
                        Act::IconChoose(name.clone()),
                    )),
                    Entry::Item(item(
                        "schedule-refresh-cw",
                        "Detect",
                        None,
                        Act::IconSet(name.clone(), None),
                    )),
                    Entry::Item(item(
                        "indicators-minus",
                        "Letters only",
                        None,
                        Act::IconSet(name.clone(), Some(String::new())),
                    )),
                    // One image behind every pane of the project's terminal area.
                    Entry::Head("BACKGROUND".into()),
                    Entry::Item(item(
                        "documents-folder-open",
                        "Choose image…",
                        None,
                        Act::BackgroundChoose(name.clone()),
                    )),
                ]
                .into_iter()
                // Only an image shows through the panes, so the opacity waits for one.
                .chain(p.background.is_some().then(|| {
                    Entry::Item(item(
                        "tools-sparkles",
                        "Opacity…",
                        None,
                        Act::BackgroundOpacity(name.clone()),
                    ))
                }))
                .chain([Entry::Item(Item {
                    disabled: p.background.is_none(),
                    ..item(
                        "indicators-minus",
                        "None",
                        None,
                        Act::BackgroundNone(name.clone()),
                    )
                })])
                .collect(),
            ),
        };
        let at = beside(&from, wide);
        self.open_ctx(title.to_owned(), entries, at, from.pc);
        if let Some(m) = &mut self.ctx {
            m.parent = Some(Box::new(from));
        }
    }

    pub(crate) fn tree_launch(
        &mut self,
        name: &str,
        path: PathBuf,
        title: String,
        at: Point<Pixels>,
    ) {
        let lead = self.skipper_start_item(name);
        let first = usize::from(lead.is_some());
        let mut entries: Vec<_> = lead
            .into_iter()
            .map(|i| {
                Entry::Item(Item {
                    hint: "1".into(),
                    key: Some("1"),
                    ..i
                })
            })
            .collect();
        entries.extend(self.launch_items(
            first,
            |i| Act::StartAt(path.clone(), i),
            self.tree_read_only(),
        ));
        entries.push(Entry::Item(Item {
            disabled: self.tree_read_only(),
            ..item(
                "code-group",
                "New group",
                None,
                Act::GroupSub(name.to_owned(), path),
            )
        }));
        self.open_ctx(
            title,
            entries,
            at,
            self.project_color(self.project_named(name)),
        );
    }

    /// `worktreeMenu`: a right-click on a worktree's branch row.
    pub fn worktree_menu(&mut self, project: &str, path: &Path, at: Point<Pixels>) {
        let Some(p) = self.project_named(project).cloned() else {
            return;
        };
        let Some(w) = p.worktrees.iter().find(|w| w.path == path) else {
            return;
        };
        let locked = self.tree_read_only() || self.remote();
        let mut entries = vec![Entry::Item(Item {
            disabled: p.error.is_some() || locked,
            ..item(
                "indicators-plus",
                "New session…",
                Some("t"),
                Act::StartMenu(p.name.clone(), w.path.clone()),
            )
        })];
        // A new group stands on its own, beside New session: its layouts.
        entries.push(Entry::Item(Item {
            disabled: p.error.is_some() || locked,
            ..item(
                "code-group",
                "New group",
                None,
                Act::GroupSub(p.name.clone(), w.path.clone()),
            )
        }));
        if crate::changes::shows_changes(&p)
            && self
                .changes
                .get(&w.path)
                .is_some_and(|c| !c.files.is_empty())
        {
            entries.push(Entry::Item(Item {
                disabled: self.live(),
                ..item(
                    "code-git-branch",
                    "Review all changes",
                    None,
                    Act::ReviewChanges(w.path.clone()),
                )
            }));
        }
        entries.push(Entry::Item(item(
            "documents-folder-open",
            "Show in file manager",
            None,
            Act::Reveal(w.path.clone()),
        )));
        entries.push(Entry::Item(item(
            "code-copy",
            "Copy path",
            None,
            Act::CopyPath(w.path.clone()),
        )));
        // It refuses while one of its sessions runs there.
        if !w.is_main {
            entries.push(Entry::Item(Item {
                danger: true,
                disabled: locked || self.removing.contains(&w.path),
                ..item(
                    "tools-trash-2",
                    "Remove worktree…",
                    None,
                    Act::AskRemoveWorktree(p.name.clone(), w.path.clone()),
                )
            }));
        }
        self.open_ctx(branch_name(w), entries, at, self.project_color(Some(&p)));
    }

    /// Runs a project or worktree action. An action of another kind comes back.
    pub fn project_act(
        &mut self,
        act: Act,
        from: Option<CtxMenu>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Act> {
        let wide = f32::from(window.viewport_size().width);
        match act {
            Act::ProjectMenu(name) => self.project_menu(&name, at),
            Act::WorktreeMenu(name, path) => self.worktree_menu(&name, &path, at),
            Act::ProjectSub(name, which) => self.project_sub(&name, which, from, wide),
            Act::StartMenu(name, path) => {
                let w = self
                    .project_named(&name)
                    .and_then(|p| p.worktrees.iter().find(|w| w.path == path));
                if let Some(title) = w.map(crate::start_in) {
                    self.tree_launch(&name, path, title, at);
                } else {
                    self.error = Some("Worktree unavailable".into());
                }
            }
            Act::StartAt(cwd, agent) => {
                if self
                    .projects
                    .iter()
                    .any(|p| p.error.is_none() && p.worktrees.iter().any(|w| w.path == cwd))
                {
                    self.start_tree_session(cwd, agent.map(|a| *a), None);
                } else {
                    self.error = Some("Worktree unavailable".into());
                }
            }
            Act::NewWorktree(name) => self.new_worktree(&name, cx),
            Act::Reveal(path) => self.reveal_path(path, false, cx),
            Act::RevealFile(path) => self.reveal_path(path, true, cx),
            Act::OpenFile(path) => self.open_path(path, cx),
            Act::RefreshFolder(dir) => {
                if let Some(root) = self.root_of(&dir) {
                    self.refresh_folder(&root, &dir, cx);
                }
            }
            Act::ToggleFiles(name) => self.toggle_files(&name, cx),
            Act::ShowDiff(key) => {
                self.current = Some(key.clone());
                self.peek_row = Some(key.clone());
                self.keys = Keys::Tree;
                self.start_preview(Some(key), true, true, cx);
            }
            Act::ReviewChanges(wt) => {
                // The row must be in the list to be current.
                self.folds.remove(&wt.display().to_string());
                let key = crate::changes::head_key(&wt);
                self.current = Some(key.clone());
                self.peek_row = Some(key.clone());
                self.keys = Keys::Tree;
                // The rows draw first, so the row's preview is known.
                self.previews.borrow_mut().insert(
                    key.clone(),
                    crate::peek::Preview::Diff {
                        branch: self
                            .projects
                            .iter()
                            .flat_map(|p| &p.worktrees)
                            .find(|w| w.path == wt)
                            .map(branch_name)
                            .unwrap_or_default(),
                        base: self.changes.get(&wt).and_then(|c| c.base.clone()),
                        wt,
                        file: None,
                        wait: true,
                    },
                );
                self.start_preview(Some(key), true, true, cx);
            }
            Act::CopyPath(path) => {
                cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
            }
            Act::ProjectColor(name) => self.open_color(&name),
            Act::ProjectTheme(name) => self.project_theme_menu(&name, at),
            Act::SetProjectTheme(name, theme) => {
                self.project_edit(cx, move || {
                    skiff_core::config::set_project_theme(&name, theme.as_deref())
                });
            }
            Act::Initials(name) => self.ask_initials(&name),
            Act::AskCloseProject(name) => self.ask_close_project(&name, cx),
            Act::CloseProject(name, ids) => self.end_project(&name, ids, false, cx),
            Act::AskRemoveProject(name) => self.ask_remove_project(&name),
            Act::RemoveProject(name, ids) => self.end_project(&name, ids, true, cx),
            Act::AskRemoveWorktree(name, path) => self.ask_remove_worktree(&name, &path),
            Act::RemoveWorktree(name, path, force) => self.remove_worktree(name, path, force, cx),
            Act::ClosedMenu => {
                let mut entries: Vec<Entry> = self
                    .closed
                    .iter()
                    .map(|p| {
                        Entry::Item(item(
                            "documents-folder-open",
                            &p.name,
                            None,
                            Act::ProjectSub(p.name.clone(), "closed"),
                        ))
                    })
                    .collect();
                if entries.is_empty() {
                    entries.push(Entry::Item(Item {
                        icon: None,
                        disabled: true,
                        ..item("", "No closed projects", None, Act::ClosedMenu)
                    }));
                }
                // From the File menu it is a flyout. From the palette it stands alone.
                let at = from.as_ref().map_or(at, |m| beside(m, wide));
                self.open_ctx(
                    "Open closed project".into(),
                    entries,
                    at,
                    self.project_color(None),
                );
                if let Some(m) = &mut self.ctx {
                    m.parent = from.map(Box::new);
                }
            }
            Act::OpenClosed(name) => {
                self.selected_project = Some(name.clone());
                self.current = Some(format!("project:{name}"));
                self.folds.remove(&format!("project:{name}"));
                self.project_edit(cx, move || {
                    skiff_core::config::set_project_closed(&name, false)
                });
            }
            Act::RefreshChanges(wt) => {
                self.changes_stale.borrow_mut().insert(wt);
            }
            Act::ToggleChanges(name) => self.toggle_changes(&name, cx),
            Act::GroupSub(name, wt) => {
                let entries: Vec<Entry> = presets()
                    .into_iter()
                    .enumerate()
                    .map(|(i, (label, _))| {
                        Entry::Item(item(
                            "code-group",
                            label,
                            None,
                            Act::NewGroup(name.clone(), wt.clone(), i),
                        ))
                    })
                    .collect();
                let at = from.as_ref().map_or(at, |m| beside(m, wide));
                let pc = from.as_ref().map_or(self.project_color(None), |m| m.pc);
                self.open_ctx("New group".into(), entries, at, pc);
                if let Some(m) = &mut self.ctx {
                    m.parent = from.map(Box::new);
                }
            }
            Act::NewGroup(name, wt, index) => {
                if self.tree_read_only() || self.remote() {
                    return None;
                }
                if !self.projects.iter().any(|p| {
                    p.name == name && p.error.is_none() && p.worktrees.iter().any(|w| w.path == wt)
                }) {
                    self.error = Some("Worktree unavailable".into());
                    return None;
                }
                let Some((label, layout)) = presets().into_iter().nth(index) else {
                    return None;
                };
                // `startCanvas`: a group of empty panes in the worktree.
                self.pending_group = crate::first_slot(&layout);
                self.selected_project = Some(name);
                self.folds.remove(&wt.display().to_string());
                self.send_tree(Command::SaveGroup(Group {
                    id: String::new(),
                    name: label.to_owned(),
                    layout,
                    focus: None,
                    cwd: Some(wt.display().to_string()),
                }));
            }
            Act::IconSet(name, icon) => {
                self.project_edit(cx, move || {
                    skiff_core::config::set_project_icon(&name, icon.as_deref())
                });
            }
            Act::IconChoose(name) => self.choose_image(&name, true, cx),
            Act::BackgroundChoose(name) => self.choose_image(&name, false, cx),
            Act::BackgroundNone(name) => {
                self.project_edit(cx, move || {
                    skiff_core::config::set_project_background(&name, None)
                });
            }
            Act::BackgroundOpacity(name) => self.open_opacity(&name),
            Act::PromptFrom(branch) => {
                if let Some(p) = &mut self.prompt {
                    p.from = branch;
                }
            }
            other => return Some(other),
        }
        None
    }

    /// An edit of `projects.toml`, then the projects again. A refusal shows.
    pub fn project_edit(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> anyhow::Result<()> + Send + 'static,
    ) {
        if self.tree_read_only() || self.local_only("Projects") {
            if self.tree_read_only() {
                self.error = Some("Live tree is read-only".into());
            }
            return;
        }
        self.bg(
            cx,
            move || work().map_err(|e| e.to_string()),
            |this, result, _| {
                if let Err(e) = result {
                    this.error = Some(e);
                }
                this.send(Command::Projects);
            },
        );
    }

    /// Opens the folder in the system's file manager. `select`: the path is
    /// a file, and the file manager shows it selected in its folder. One
    /// without that opens the folder.
    pub fn reveal_path(&mut self, path: PathBuf, select: bool, cx: &mut Context<Self>) {
        if self.local_only("Folders") {
            return;
        }
        let run = |program: &str, args: &[&str]| {
            std::process::Command::new(program)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
        };
        self.bg(
            cx,
            move || -> Result<(), String> {
                let shown = path.display().to_string();
                if cfg!(target_os = "macos") {
                    let args: &[&str] = if select { &["-R", &shown] } else { &[&shown] };
                    let status = run("open", args).map_err(|e| format!("open: {e}"))?;
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(format!("open: {status}"))
                    };
                }
                if select {
                    let uri = format!("['file://{shown}']");
                    let asked = run(
                        "gdbus",
                        &[
                            "call",
                            "--session",
                            "--dest",
                            "org.freedesktop.FileManager1",
                            "--object-path",
                            "/org/freedesktop/FileManager1",
                            "--method",
                            "org.freedesktop.FileManager1.ShowItems",
                            &uri,
                            "",
                        ],
                    );
                    if asked.is_ok_and(|s| s.success()) {
                        return Ok(());
                    }
                }
                let dir = if select {
                    path.parent().unwrap_or(&path).to_owned()
                } else {
                    path.clone()
                };
                let status = std::process::Command::new("xdg-open")
                    .arg(dir)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map_err(|e| format!("xdg-open: {e}"))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("xdg-open: {status}"))
                }
            },
            |this, result, _| {
                if let Err(e) = result {
                    this.error = Some(e);
                }
            },
        );
    }

    /// Icon › Choose file… and Background › Choose image…: the system's file
    /// picker, then the icon or the background is that file. An icon in the
    /// project is kept by its path from the project.
    fn choose_image(&mut self, name: &str, icon: bool, cx: &mut Context<Self>) {
        let Some(root) = self.project_named(name).map(|p| p.path.clone()) else {
            return;
        };
        let name = name.to_owned();
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if icon {
                    format!("Icon for {name}")
                } else {
                    format!("Background for {name}")
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let chosen = paths.await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(Err(e)) = &chosen {
                    // No file picker on this system: the fault shows.
                    view.error = Some(format!("Cannot open the file picker. {e}"));
                }
                if let Ok(Ok(Some(mut picked))) = chosen
                    && !picked.is_empty()
                {
                    let file = picked.remove(0);
                    let own = file
                        .strip_prefix(&root)
                        .unwrap_or(&file)
                        .display()
                        .to_string();
                    let whole = file.display().to_string();
                    view.project_edit(cx, move || {
                        if icon {
                            skiff_core::config::set_project_icon(&name, Some(&own))
                        } else {
                            skiff_core::config::set_project_background(&name, Some(&whole))
                        }
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Each project's icon file: the one its settings name, else one found in the folder.
    pub fn read_icons(&self, cx: &mut Context<Self>) {
        self.bg(
            cx,
            || {
                skiff_core::config::load()
                    .map(|c| c.projects)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|p| {
                        let file = skiff_core::project::icon_file(&p.path, p.icon.as_deref())?;
                        Some((p.name, file))
                    })
                    .collect::<std::collections::HashMap<String, PathBuf>>()
            },
            |this, icons, _| this.icons = icons,
        );
    }

    // ---- New worktree ----

    /// `newWorktree`: reads the branches, then asks for one.
    pub fn new_worktree(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(p) = self.project_named(name) else {
            return;
        };
        if self.tree_read_only()
            || self.remote()
            || p.kind == ProjectKind::Folder
            || p.error.is_some()
        {
            return;
        }
        let name = name.to_owned();
        let project = name.clone();
        self.bg(
            cx,
            move || skiff_core::project::branches(&project).ok(),
            move |this, read, _| {
                let known = read.is_some();
                let (head, branches) = read.unwrap_or_default();
                let local: Vec<&str> = branches
                    .iter()
                    .filter(|b| !b.remote)
                    .map(|b| b.name.as_str())
                    .collect();
                // A remote's branch is offered by its own name, as git checks it out.
                let mut free: Vec<String> = Vec::new();
                for b in &branches {
                    let own = if b.remote {
                        let short = b.name.split_once('/').map_or(b.name.as_str(), |(_, n)| n);
                        (!local.contains(&short)).then(|| short.to_owned())
                    } else {
                        (!b.worktree).then(|| b.name.clone())
                    };
                    if let Some(n) = own.filter(|n| !free.contains(n)) {
                        free.push(n);
                    }
                }
                let mut from_list: Vec<String> = Vec::new();
                if known && head.is_none() {
                    from_list.push(String::new());
                }
                from_list.extend(branches.iter().map(|b| b.name.clone()));
                let head = head.unwrap_or_default();
                this.open_prompt(Prompt {
                    title: format!("New worktree in {name}"),
                    body: if free.is_empty() {
                        "Git makes a new branch and checks it out in its own folder next to the project."
                    } else {
                        "Type a new branch name, or pick a branch with no worktree. Git checks it out in its own folder next to the project."
                    }
                    .into(),
                    placeholder: "a branch name".into(),
                    action: "Create".into(),
                    options: free,
                    options_head: "Branches without a worktree".into(),
                    from: head.clone(),
                    from_list,
                    ask: Ask::Worktree {
                        project: name,
                        head,
                        known,
                    },
                    ..Default::default()
                });
            },
        );
    }

    /// The dialog's Create: git makes the worktree, and its row is the current one.
    pub fn add_worktree(
        &mut self,
        project: String,
        branch: String,
        base: Option<String>,
        checkout: bool,
        cx: &mut Context<Self>,
    ) {
        if self.tree_read_only() || self.local_only("Worktrees") {
            return;
        }
        let name = project.clone();
        self.bg(
            cx,
            move || {
                skiff_core::project::add_worktree(&project, &branch, base.as_deref(), checkout)
                    .map_err(|e| e.to_string())
            },
            move |this, result, _| match result {
                Ok(w) => {
                    this.close_prompt();
                    this.folds.remove(&format!("project:{name}"));
                    this.selected_project = Some(name);
                    this.current = Some(w.path.display().to_string());
                    this.keys = Keys::Tree;
                    this.send(Command::Projects);
                }
                // The error stays in the dialog.
                Err(e) => {
                    if let Some(p) = &mut this.prompt {
                        p.busy = false;
                        p.error = Some(e);
                    }
                }
            },
        );
    }

    fn ask_initials(&mut self, name: &str) {
        let Some(p) = self.project_named(name) else {
            return;
        };
        let short = p.short.clone();
        self.open_prompt(Prompt {
            title: format!("Initials for {name}"),
            body: "Up to 3 characters on the project's row in the side panel. Leave the field empty to use the first 3 letters of the name. A project icon replaces the letters.".into(),
            placeholder: "the initials".into(),
            action: "Set initials".into(),
            value: short,
            allow_empty: true,
            max: Some(3),
            ask: Ask::Initials(name.to_owned()),
            ..Default::default()
        });
    }

    // ---- Project theme ----

    /// The themes for the project. The first row is the level above: the app's.
    fn project_theme_menu(&mut self, name: &str, at: Point<Pixels>) {
        let Some(p) = self.project_named(name) else {
            return;
        };
        let now = p.theme.clone();
        let pc = self.project_color(Some(p));
        let row = |id: Option<&str>, label: &str| {
            Entry::Item(Item {
                icon: (id == now.as_deref()).then_some("indicators-check"),
                glyph: false,
                flip: false,
                label: label.to_owned(),
                hint: String::new(),
                key: None,
                danger: false,
                disabled: false,
                act: Act::SetProjectTheme(name.to_owned(), id.map(str::to_owned)),
            })
        };
        let themes = skiff_core::theme::list();
        let mut entries = vec![row(None, "Same as app"), Entry::Sep];
        entries.extend(themes.iter().map(|t| row(Some(&t.id), &t.name)));
        let lit = themes
            .iter()
            .position(|t| Some(&t.id) == now.as_ref())
            .map_or(0, |i| i + 2);
        self.menu = None;
        self.ctx = Some(CtxMenu {
            title: format!("Project theme: {name}"),
            entries,
            at,
            lit,
            pc,
            filter: true,
            ..Default::default()
        });
    }

    // ---- Close and remove ----

    /// The project's sessions, the ones that run, and one line per worktree
    /// that has any, for a confirmation.
    fn project_sessions(&self, name: &str) -> (Vec<String>, usize, String) {
        let Some(pi) = self.projects.iter().position(|p| p.name == name) else {
            return Default::default();
        };
        let (mut ids, mut running, mut lines) = (Vec::new(), 0, Vec::new());
        for (wi, w) in worktrees(&self.projects[pi]).into_iter().enumerate() {
            let list: Vec<usize> = (0..self.screens.len())
                .filter(|&i| {
                    self.session_place(&self.screens[i].info)
                        .is_some_and(|pl| pl.project == pi && pl.worktree == wi)
                })
                .collect();
            if list.is_empty() {
                continue;
            }
            lines.push(format!("{}:", branch_name(w)));
            for i in list {
                let s: &SessionInfo = &self.screens[i].info;
                ids.push(s.id.clone());
                if s.state != SessionState::Done {
                    running += 1;
                }
                let state = match s.state {
                    SessionState::Working => " (working)",
                    SessionState::Waiting => " (waiting)",
                    _ => "",
                };
                if self.has_own_row(s) {
                    lines.push(format!(
                        "  {} · {}",
                        self.task_title(s),
                        self.skipper_end_body(s)
                    ));
                    continue;
                }
                lines.push(format!(
                    "  {} · {}{state}",
                    Self::agent_name(s),
                    self.screens[i].name()
                ));
            }
        }
        (ids, running, lines.join("\n"))
    }

    /// `closeProject`: with running sessions, asks first: they end.
    fn ask_close_project(&mut self, name: &str, cx: &mut Context<Self>) {
        let (ids, running, list) = self.project_sessions(name);
        if running == 0 {
            return self.end_project(name, ids, false, cx);
        }
        self.confirm = Some(Confirm {
            title: format!("Close {name}?"),
            body: format!(
                "Ends {running} running {}. Their unsaved work in the terminal is lost.\n\n{list}\n\nThe project keeps its settings. Open it again from File › Open closed project.",
                plural(running)
            ),
            action: format!("End {running} {} and close", plural(running)),
            act: Act::CloseProject(name.to_owned(), ids),
        });
    }

    /// `removeProject`: always asks.
    fn ask_remove_project(&mut self, name: &str) {
        let Some(p) = self.project_named(name) else {
            return;
        };
        let path = p.path.display().to_string();
        let (ids, running, list) = self.project_sessions(name);
        let forgets = format!(
            "Skiff forgets this project and its settings: color, icon, background and theme. The folder {path} and its worktrees stay on disk."
        );
        self.confirm = Some(Confirm {
            title: format!("Remove {name}?"),
            body: if running == 0 {
                forgets
            } else {
                format!(
                    "{forgets}\n\nEnds {running} running {}. Their unsaved work in the terminal is lost.\n\n{list}",
                    plural(running)
                )
            },
            action: if running == 0 {
                "Remove project".into()
            } else {
                format!("End {running} {} and remove", plural(running))
            },
            act: Act::RemoveProject(name.to_owned(), ids),
        });
    }

    /// Ends the project's sessions, then closes the project or removes it.
    /// The folder stays on disk.
    fn end_project(&mut self, name: &str, ids: Vec<String>, remove: bool, cx: &mut Context<Self>) {
        if self.tree_read_only() || self.local_only("Projects") {
            return;
        }
        if self
            .project_sessions(name)
            .0
            .iter()
            .any(|id| !ids.contains(id))
        {
            self.error = Some("Project sessions changed. Open the menu again.".into());
            return;
        }
        let name = name.to_owned();
        let project = name.clone();
        self.bg_client(
            cx,
            move |client| async move {
                crate::daemon::end_sessions(&client, ids).await?;
                if remove {
                    skiff_core::config::remove_project(&project)
                } else {
                    skiff_core::config::set_project_closed(&project, true)
                }
            },
            move |this, result, _| match result {
                Err(e) => this.error = Some(e.to_string()),
                Ok(()) if !this.remote() => {
                    this.leave_project(&name);
                    this.send(Command::Projects);
                }
                _ => {}
            },
        );
    }

    fn leave_project(&mut self, name: &str) {
        // A neighbor shows: the project after it, else the one before.
        let at = self.projects.iter().position(|p| p.name == name);
        let next = at.and_then(|i| {
            self.projects
                .get(i + 1)
                .or_else(|| i.checked_sub(1).and_then(|j| self.projects.get(j)))
                .map(|p| p.name.clone())
        });
        if self.selected_project.as_deref() == Some(name) {
            self.selected_project = next.clone();
        }
        let gone = self
            .current
            .as_deref()
            .and_then(|row| self.row_project(row))
            .is_some_and(|p| p == name);
        if gone {
            self.current = next.map(|n| format!("project:{n}"));
        }
        if self.just_added.as_deref() == Some(name) {
            self.just_added = None;
        }
    }

    /// The project a tree row is in: a project's row or one of its worktrees.
    fn row_project(&self, row: &str) -> Option<String> {
        if let Some(name) = row.strip_prefix("project:") {
            return Some(name.to_owned());
        }
        self.projects
            .iter()
            .find(|p| p.worktrees.iter().any(|w| w.path == Path::new(row)))
            .map(|p| p.name.clone())
    }

    // ---- Remove worktree ----

    fn ask_remove_worktree(&mut self, project: &str, path: &Path) {
        let Some(w) = self
            .project_named(project)
            .and_then(|p| p.worktrees.iter().find(|w| w.path == path))
        else {
            return;
        };
        self.confirm = Some(Confirm {
            title: format!("Remove worktree {}?", branch_name(w)),
            body: format!(
                "Deletes the folder {}.\nThe branch stays. Git also deletes ignored files in it, such as .env and build output.",
                path.display()
            ),
            action: "Remove worktree".into(),
            act: Act::RemoveWorktree(project.to_owned(), path.to_owned(), false),
        });
    }

    /// Git removes the worktree. It refuses uncommitted changes: then this
    /// asks again, and forces only on a yes.
    fn remove_worktree(
        &mut self,
        project: String,
        path: PathBuf,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if self.tree_read_only() || self.remote() || !self.removing.insert(path.clone()) {
            return;
        }
        let branch = self
            .project_named(&project)
            .and_then(|p| p.worktrees.iter().find(|w| w.path == path))
            .map(branch_name)
            .unwrap_or_default();

        let (name, dir) = (project.clone(), path.clone());
        self.bg_client(
            cx,
            move |client| async move {
                let sessions = client.list_sessions().await.map_err(|e| e.to_string())?;
                skiff_core::project::remove_worktree(&name, &dir, force, &sessions)
                    .map_err(|e| e.to_string())
            },
            move |this, result, _| {
                this.removing.remove(&path);
                match result {
                    Ok(()) => {
                        if this.current.as_deref() == Some(&path.display().to_string()) {
                            this.current = Some(format!("project:{project}"));
                        }
                        this.send(Command::Projects);
                    }
                    Err(e) if !force && e.contains("uncommitted changes") => {
                        this.confirm = Some(Confirm {
                            title: format!("Worktree {branch} has uncommitted changes"),
                            body: "Removing it deletes them. You cannot get them back.\nCommits on the branch stay.".into(),
                            action: "Remove anyway".into(),
                            act: Act::RemoveWorktree(project, path, true),
                        });
                    }
                    Err(e) => this.error = Some(e),
                }
            },
        );
    }
}

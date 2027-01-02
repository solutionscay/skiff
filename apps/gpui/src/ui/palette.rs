//! The command list of the menu bar and the palette, and the palette, as
//! `app/commands.ts` and `ui/switcher.ts` do them. The list has the desktop
//! app's commands that this client has, in its order.
//!
//! The palette is a GPUI Kit Base `Dialog`: the Kit owns the modal layer and
//! the ground. The query is its one stop and has the keys while it is open.
use crate::i18n;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, ParentElement, RenderOnce, StatefulInteractiveElement, Styled, Window,
    base::{Dialog, DialogBackdrop, DialogPopup},
    div,
    prelude::FluentBuilder,
    px, rgb,
};
use skiff_core::session::{SessionInfo, SessionState};

use super::{Act, Cmd, Entry, Found, Palette, fuzzy, key_label};
use crate::{
    Workspace,
    prompt::{HOST, stop},
    theme::Tokens,
    tree::rgba_of,
};

/// The palette over the Kit's `Dialog`: the ground and the panel.
#[derive(IntoElement)]
struct Shell {
    view: Entity<Workspace>,
    focus: FocusHandle,
    t: Tokens,
    /// `.sw-panel`'s `aria-label`.
    title: &'static str,
    content: Vec<AnyElement>,
    /// Where the page starts: under the window's own title bar and the menu bar.
    top: f32,
    /// `#switcher`'s left padding, and `.sw-panel`'s width.
    left: f32,
    width: f32,
}

impl RenderOnce for Shell {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        // The palette's own key, from the Kit or from a press on the ground.
        let key = |view: &Entity<Workspace>, key: &'static str| {
            let view = view.clone();
            move |window: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.palette_key(key, window, cx);
                    cx.notify();
                });
            }
        };
        let escape = key(&self.view, "escape");
        let ground = key(&self.view, "escape");
        let enter = key(&self.view, "enter");
        let top = px(self.top);
        Dialog::new(cx)
            // `#switcher`: the panel hangs from the top of the page, over
            // the search cell of the top bar.
            .items_start()
            .justify_start()
            .pt(top)
            .pl(px(self.left))
            // The window's own bars stay clear: a press on them is theirs.
            .dismiss_below_y(top)
            .focus_handle(self.focus)
            .accessibility_label(self.title)
            // The app closes the palette.
            .on_cancel(move |_, window, cx| {
                escape(window, cx);
                false
            })
            // Enter runs the lit row.
            .on_ok(move |_, window, cx| {
                enter(window, cx);
                false
            })
            .backdrop(
                DialogBackdrop::new().absolute().size_full().child(
                    // `#switcher`'s ground covers the page. What is under it
                    // takes no pointer. A press here closes.
                    div()
                        .id("switcher")
                        .absolute()
                        .top(top)
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .occlude()
                        .bg(rgba_of(t.bg_deep, 0.7))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            ground(window, cx);
                        }),
                ),
            )
            .popup(
                DialogPopup::new()
                    .w(px(self.width))
                    .flex()
                    .flex_col()
                    .bg(rgb(t.bg_panel))
                    .border_1()
                    .border_t_0()
                    .border_color(rgb(t.rule_strong))
                    .text_size(px(13.))
                    .text_color(rgb(t.text))
                    .font_family("Inter")
                    .children(self.content),
            )
    }
}

impl Workspace {
    /// `commands`: the commands of the menus and the palette, in the order
    /// of `drafts()` in commands.ts. Each has the desktop app's name for it.
    /// A command that cannot run shows greyed out in its menu, and the
    /// palette leaves it out. A command with no code in this client is
    /// [`Act::Absent`], and it is off.
    pub fn commands(&self) -> Vec<Cmd> {
        let s = self.key_session().and_then(|id| self.find(&id));
        let can_edit = self.active_index().is_some() || self.settings.is_some();
        let shown = self
            .active
            .as_ref()
            .is_some_and(|a| self.shown_ids().contains(a));
        let named = s.is_some_and(|i| {
            let info = &self.screens[i].info;
            !info.coordinator && info.skipper.is_none()
        });
        let grouped = self
            .active
            .as_ref()
            .is_some_and(|a| self.shown_group().is_some() && self.shown_ids().contains(a));
        // In a Skipper group, the same command takes the Skipper out of the group.
        let grouped = grouped || self.skipper_group_ids().is_some();
        // `currentProject`: the project the keys act on.
        let project = self
            .key_project()
            .and_then(|n| self.projects.iter().find(|p| p.name == n));
        let has_project = project.is_some();
        let name = project.map(|p| p.name.clone()).unwrap_or_default();
        let admiral = self.admiral().is_some();
        // The Skipper on screen has a pane to show beside it.
        let has_children = !self.ledger_children().is_empty();
        let split_child = self.active.is_some() && self.ledger_split_child() == self.active;
        let row = self.current.as_deref().unwrap_or("session:");
        let session_row = self.modes_on() || row.starts_with("session:");
        let can_split = shown
            && !split_child
            && self.shown_ids().len() < 4
            && self.active_index().is_some_and(|i| !self.screens[i].info.coordinator);
        let cmd = |section: &'static str,
                   id: &'static str,
                   label: &str,
                   key: Option<&'static str>,
                   act: Act,
                   on: bool|
         -> Cmd {
            Cmd {
                section,
                id,
                label: label.to_owned(),
                key,
                act,
                on,
            }
        };
        let absent = |section: &'static str,
                      id: &'static str,
                      label: &str,
                      key: Option<&'static str>|
         -> Cmd { cmd(section, id, label, key, Act::Absent, false) };
        let mut cmds: Vec<Cmd> = vec![
            cmd(
                "File",
                "cmd.newSession",
                "New session…",
                Some("t"),
                Act::Key("t"),
                self.target_worktree().is_some(),
            ),
            cmd(
                "File",
                "cmd.newSessionInProject",
                "New session in project…",
                Some("new-session-in-project"),
                Act::Key("new-session-in-project"),
                self.projects.iter().any(|p| !p.closed && !p.worktrees.is_empty()),
            ),
            cmd(
                "File",
                "cmd.newWorktree",
                "New worktree…",
                Some("n"),
                Act::Key("n"),
                !self.remote()
                    && project.is_some_and(|p| {
                        p.kind != skiff_core::project::ProjectKind::Folder && p.error.is_none()
                    }),
            ),
            cmd(
                "File",
                "cmd.addProject",
                "Add project…",
                Some("o"),
                Act::Key("o"),
                !self.remote(),
            ),
            cmd(
                "File",
                "cmd.openClosedProject",
                "Open closed project",
                None,
                Act::ClosedMenu,
                !self.remote() && !self.closed.is_empty(),
            ),
            cmd(
                "File",
                "cmd.projectMenu",
                "Project menu…",
                None,
                Act::ProjectMenu(name.clone()),
                has_project,
            ),
            cmd(
                "File",
                "cmd.closeProject",
                "Close project",
                None,
                Act::AskCloseProject(name.clone()),
                has_project,
            ),
            cmd(
                "File",
                "cmd.removeProject",
                "Remove project…",
                None,
                Act::AskRemoveProject(name),
                has_project,
            ),
            cmd(
                "File",
                "cmd.newWorkspace",
                "New workspace…",
                None,
                Act::WorkspaceNew,
                !self.remote(),
            ),
            cmd(
                "File",
                "cmd.openWorkspace",
                "Open workspace…",
                None,
                Act::WorkspaceChoose,
                !self.remote(),
            ),
            cmd(
                "File",
                "cmd.openRecentWorkspace",
                "Open recent workspace",
                None,
                Act::WorkspaceRecent,
                !self.remote(),
            ),
            cmd(
                "File",
                "cmd.editWorkspace",
                "Edit workspace…",
                None,
                Act::WorkspaceEdit,
                !self.remote() && self.workspace.is_some(),
            ),
            cmd(
                "File",
                "cmd.showAllProjects",
                "Show all projects",
                None,
                Act::WorkspaceClose,
                self.workspace.is_some(),
            ),
            cmd(
                "File",
                "cmd.images",
                "Files…",
                Some("images"),
                Act::Key("images"),
                !self.remote(),
            ),
            cmd(
                "File",
                "cmd.settings",
                "Settings",
                Some(","),
                Act::Settings,
                true,
            ),
            cmd("File", "cmd.quit", "Quit", Some("q"), Act::Quit, true),
            cmd(
                "Edit",
                "cmd.copy",
                "Copy",
                Some("c"),
                Act::Key("c"),
                can_edit,
            ),
            cmd(
                "Edit",
                "cmd.paste",
                "Paste",
                Some("v"),
                Act::Key("v"),
                can_edit && !self.skipper_row_blocks_paste(),
            ),
            cmd(
                "Edit",
                "cmd.imagesGallery",
                "Settings › Files…",
                Some("images-gallery"),
                Act::SettingsTab(crate::settings::Tab::Files),
                true,
            ),
            cmd(
                "Edit",
                "cmd.find",
                "Find…",
                Some("find"),
                Act::Key("f"),
                shown,
            ),
            cmd(
                "Edit",
                "cmd.rename",
                "Rename session",
                Some("r"),
                Act::Key("r"),
                named,
            ),
            cmd(
                "Edit",
                "cmd.sessionTheme",
                "Session theme…",
                Some("theme"),
                Act::SessionTheme(self.key_session().unwrap_or_default()),
                s.is_some(),
            ),
            cmd(
                "Edit",
                "cmd.sendTask",
                "Send task…",
                Some("send-task"),
                Act::Key("send-task"),
                !self.hosts.down,
            ),
            cmd(
                "Edit",
                "cmd.endSession",
                "End session…",
                Some("k"),
                Act::Key("k"),
                s.is_some() || !self.tree_selection.is_empty(),
            ),
            cmd(
                "View",
                "cmd.palette",
                "Command palette",
                Some("p"),
                Act::Key("p"),
                true,
            ),
            cmd(
                "View",
                "cmd.sessionNext",
                "Next session",
                Some("down"),
                Act::Key("down"),
                true,
            ),
            cmd(
                "View",
                "cmd.sessionPrev",
                "Previous session",
                Some("up"),
                Act::Key("up"),
                true,
            ),
            cmd(
                "View",
                "cmd.listMain",
                "Main worktree",
                Some("home"),
                Act::Key("home"),
                true,
            ),
            cmd(
                "View",
                "cmd.splitRight",
                "Add pane right…",
                Some("d"),
                Act::Key("d"),
                can_split,
            ),
            cmd(
                "View",
                "cmd.splitDown",
                "Add pane below…",
                Some("s"),
                Act::Key("s"),
                can_split,
            ),
            // With the keys in the child of a Skipper split, the close key closes the split.
            if split_child {
                cmd(
                    "View",
                    "cmd.closeSplit",
                    "Close the split",
                    Some("w"),
                    Act::Key("w"),
                    true,
                )
            } else {
                cmd(
                    "View",
                    "cmd.removeFromGroup",
                    "Remove from group",
                    Some("w"),
                    Act::Key("w"),
                    grouped,
                )
            },
        ];
        // The two task dialogs are off: no palette command and no menu item.
        if !crate::task_dialog::ENABLED {
            cmds.retain(|c| !matches!(c.id, "cmd.newSessionInProject" | "cmd.sendTask"));
        }
        // `groupCloseEntries`: Ungroup and Kill all sessions…, for the group on screen.
        if let Some(g) = self.shown_group() {
            for e in self.group_close_items(g) {
                if let Entry::Item(i) = e {
                    let id = if matches!(i.act, Act::Ungroup(_)) {
                        "group.ungroup"
                    } else if crate::tree_selection::empty_layout(g) {
                        "gpui.removeGroup"
                    } else {
                        "group.killAll"
                    };
                    cmds.push(cmd("View", id, &i.label, None, i.act, !i.disabled));
                }
            }
        } else {
            cmds.push(absent("View", "group.ungroup", "Ungroup", None));
        }
        cmds.extend([
            cmd(
                "View",
                "cmd.missionControl",
                "Mission control",
                Some("mission-control"),
                Act::Key("a"),
                true,
            ),
            cmd(
                "View",
                "gpui.cmdBoardSchedules",
                "Schedules in mission control",
                None,
                Act::Schedules,
                true,
            ),
            cmd(
                "View",
                "cmd.usage",
                "Usage",
                Some("usage"),
                Act::SettingsTab(crate::settings::Tab::Usage),
                true,
            ),
            cmd(
                "View",
                "cmd.nextWaiting",
                "Next waiting",
                Some("j"),
                Act::Key("j"),
                true,
            ),
            cmd(
                "View",
                "cmd.showSkiffAgent",
                &format!(
                    "{} {}",
                    if admiral { "Show" } else { "Start" },
                    self.main_name
                ),
                Some("l"),
                Act::Admiral,
                admiral || !self.remote(),
            ),
            cmd(
                "View",
                "cmd.showTree",
                if self.skippers_view {
                    "Show tree"
                } else {
                    "Show Skippers"
                },
                Some("sidebar-view"),
                Act::SidebarView,
                true,
            ),
            cmd(
                "View",
                "cmd.showLedger",
                if self.ledger.folded {
                    "Show Ledger"
                } else {
                    "Hide Ledger"
                },
                Some("ledger"),
                Act::Key("ledger"),
                self.ledger_shown(),
            ),
            // The panel's Changes and Files views of the selected pane's worktree.
            cmd(
                "View",
                "menu.changes",
                "Changes",
                Some("project-changes"),
                Act::Key("g"),
                self.ledger_shown() && self.tab_ok(crate::ledger::Tab::Changes),
            ),
            cmd(
                "View",
                "menu.files",
                "Files",
                Some("project-files"),
                Act::Key("h"),
                self.ledger_shown() && self.tab_ok(crate::ledger::Tab::Files),
            ),
            cmd(
                "View",
                "gpui.cmdTasks",
                "Tasks",
                Some("ledger-tasks"),
                Act::Key("ledger-tasks"),
                self.ledger_shown() && self.tab_ok(crate::ledger::Tab::Tasks),
            ),
            cmd(
                "View",
                "gpui.cmdSchedules",
                "Schedules",
                Some("ledger-schedules"),
                Act::Key("ledger-schedules"),
                self.ledger_shown() && self.tab_ok(crate::ledger::Tab::Schedules),
            ),
            cmd(
                "View",
                "cmd.childNext",
                "Next child",
                Some("child-next"),
                Act::Key("pagedown"),
                has_children,
            ),
            cmd(
                "View",
                "cmd.childPrev",
                "Previous child",
                Some("child-prev"),
                Act::Key("pageup"),
                has_children,
            ),
            cmd(
                "View",
                "cmd.back",
                "Back to last session",
                Some("b"),
                Act::Key("b"),
                self.previous.is_some()
                    || self.active.as_deref().is_some_and(|a| self.way_back(a).is_some()),
            ),
            cmd(
                "View",
                "cmd.focusMode",
                if self.focus_mode {
                    "Leave focus mode"
                } else {
                    "Focus mode"
                },
                Some("e"),
                Act::Key("e"),
                self.focus_mode
                    || shown && (session_row || row.starts_with("group:") || self.skipper_head_shown()),
            ),
            cmd(
                "View",
                "cmd.maximize",
                if self.maximized.is_some() {
                    "Restore pane"
                } else {
                    "Maximize pane"
                },
                Some("enter"),
                Act::Key("enter"),
                self.maximized.is_some() || shown && session_row,
            ),
            cmd(
                "View",
                "cmd.fontBigger",
                "Bigger text",
                Some("="),
                Act::Font(1, false),
                true,
            ),
            cmd(
                "View",
                "cmd.fontSmaller",
                "Smaller text",
                Some("-"),
                Act::Font(-1, false),
                true,
            ),
            cmd(
                "View",
                "cmd.fontReset",
                "Reset text size",
                Some("0"),
                Act::Font(0, false),
                true,
            ),
            cmd(
                "View",
                "cmd.appFontBigger",
                "Bigger app text",
                Some("app-font-bigger"),
                Act::Font(1, true),
                true,
            ),
            cmd(
                "View",
                "cmd.appFontSmaller",
                "Smaller app text",
                Some("app-font-smaller"),
                Act::Font(-1, true),
                true,
            ),
            cmd(
                "View",
                "cmd.appFontReset",
                "Reset app text size",
                Some("app-font-reset"),
                Act::Font(0, true),
                true,
            ),
        ]);
        cmds.extend(self.help_commands());
        self.menu_commands(&mut cmds);
        cmds
    }

    pub fn palette_items(&self) -> Vec<Found> {
        let t = self.tokens;
        let command = |section: &str, primary: String, meta: String, act: Act| Found {
            kind: i18n::tr("switcher.kind.command"),
            state: None,
            color: t.text_3,
            text: format!("{section} {primary}"),
            primary,
            secondary: section.to_owned(),
            meta,
            act,
        };
        let mut out: Vec<Found> = Vec::new();
        for Cmd {
            section,
            id,
            label,
            key,
            act,
            on,
        } in self.commands()
        {
            if !on || id == "cmd.palette" {
                continue;
            }
            // A command with a flyout lists each item of the flyout.
            let leaves: Option<Vec<(String, Act)>> = match id {
                "cmd.openClosedProject" => Some(
                    self.closed
                        .iter()
                        .map(|p| (p.name.clone(), Act::OpenClosed(p.name.clone())))
                        .collect(),
                ),
                "cmd.openRecentWorkspace" => Some(
                    self.workspace_entries()
                        .into_iter()
                        .filter_map(|e| match e {
                            Entry::Item(i) if !i.disabled && !i.act.flyout() => {
                                Some((i.label, i.act))
                            }
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            };
            match leaves {
                Some(leaves) => out.extend(leaves.into_iter().map(|(name, act)| {
                    command(
                        section,
                        format!("{label} \u{203a} {name}"),
                        String::new(),
                        act,
                    )
                })),
                None => out.push(command(
                    section,
                    label,
                    key.map(key_label).unwrap_or_default(),
                    act,
                )),
            }
        }
        // `bySessionPriority`: the ones that wait first, then unread, then the latest output.
        let mut order: Vec<usize> = (0..self.screens.len()).collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (&self.screens[a].info, &self.screens[b].info);
            let rank = |s: &SessionInfo| match s.state {
                SessionState::Waiting => 0,
                SessionState::Idle if s.unread => 1,
                SessionState::Working => 2,
                SessionState::Idle => 3,
                SessionState::Done => 4,
            };
            rank(a)
                .cmp(&rank(b))
                .then(b.last_output_at.cmp(&a.last_output_at))
                .then(a.id.cmp(&b.id))
        });
        for i in order {
            let s = &self.screens[i].info;
            let place = self.session_place(s);
            let whereabouts = match place {
                Some(pl) => {
                    let p = &self.projects[pl.project];
                    let w = crate::worktrees(p)[pl.worktree];
                    format!(
                        "{} / {}",
                        p.name,
                        w.branch
                            .clone()
                            .unwrap_or_else(|| crate::base_name(&w.path))
                    )
                }
                None => format!("{} / {}", i18n::tr("sidebar.other"), s.cwd.display()),
            };
            let word = match s.state {
                SessionState::Waiting => "waiting",
                SessionState::Working => "working",
                SessionState::Idle => "idle",
                SessionState::Done => "done",
            };
            let localized = i18n::state_word(s.state);
            let primary = self.session_label(i);
            out.push(Found {
                kind: localized,
                state: Some(s.state),
                color: self.project_color(place.map(|pl| &self.projects[pl.project])),
                // The state matches by its shown word and by its id.
                text: format!(
                    "{whereabouts} {} {} {localized} {word}",
                    Self::agent_name(s),
                    self.screens[i].name()
                ),
                primary,
                secondary: whereabouts,
                meta: if matches!(s.state, SessionState::Waiting | SessionState::Idle) {
                    localized.to_owned()
                } else {
                    String::new()
                },
                act: Act::Show(s.id.clone()),
            });
        }
        for p in &self.closed {
            let primary = i18n::arg("palette.openProject", "name", &p.name);
            out.push(Found {
                kind: i18n::tr("switcher.kind.command"),
                state: None,
                color: self.project_color(Some(p)),
                text: format!("{primary} {} closed", i18n::tr("palette.closed")),
                primary,
                secondary: i18n::tr("palette.closed").to_owned(),
                meta: String::new(),
                act: Act::OpenClosed(p.name.clone()),
            });
        }
        // A plain folder has no worktrees to pick.
        for p in &self.projects {
            if p.kind == skiff_core::project::ProjectKind::Folder {
                continue;
            }
            for (wi, w) in p.worktrees.iter().enumerate() {
                let mut branch = w
                    .branch
                    .clone()
                    .unwrap_or_else(|| crate::base_name(&w.path));
                // `namesFor`: a name that two worktrees share shows with its folder.
                let shared = self
                    .projects
                    .iter()
                    .flat_map(|x| &x.worktrees)
                    .filter(|x| x.branch.as_deref() == Some(branch.as_str()))
                    .count()
                    > 1;
                if shared {
                    branch = format!("{branch} · {}", w.path.display());
                }
                let n = self
                    .screens
                    .iter()
                    .filter(|s| {
                        self.session_place(&s.info).is_some_and(|pl| {
                            self.projects[pl.project].name == p.name && pl.worktree == wi
                        })
                    })
                    .count();
                out.push(Found {
                    kind: i18n::tr("switcher.kind.worktree"),
                    state: None,
                    color: self.project_color(Some(p)),
                    text: format!("{} / {branch} worktree worktree", p.name),
                    primary: branch,
                    secondary: p.name.clone(),
                    meta: i18n::tn("palette.sessions", n as usize, &[]),
                    act: Act::Worktree(p.name.clone(), w.path.clone()),
                });
            }
        }
        out
    }

    /// The rows for the query: all of them, or the fuzzy matches by score. Fifty at most.
    fn palette_found(&self) -> Vec<Found> {
        let all = self.palette_items();
        if self.palette.is_none() {
            return all;
        }
        let q = self.input_text(crate::inputs::PALETTE).trim();
        if q.is_empty() {
            return all.into_iter().take(50).collect();
        }
        let mut scored: Vec<(i32, usize, Found)> = all
            .into_iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let score = fuzzy(q, &f.text);
                (score >= 0).then_some((score, i, f))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().take(50).map(|x| x.2).collect()
    }

    /// Closes the palette. The row or the terminal that had the keys has them again.
    fn close_palette(&mut self) {
        self.palette = None;
        self.inputs_clear(crate::inputs::PALETTE);
        self.keys = self.back.0.clone();
    }

    /// The window's focus goes back from the query in the next frame. One
    /// more frame after it gives the window typed text again: without it the
    /// first character typed after the palette is lost.
    fn palette_settle(window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, |_, _, cx| cx.notify());
    }

    pub fn toggle_palette(&mut self) {
        if self.palette.is_some() {
            return self.close_palette();
        }
        self.ctx = None;
        self.back = (self.keys.clone(), self.current.clone());
        self.palette = Some(Palette::default());
        self.input_open(crate::inputs::PALETTE, "");
    }

    /// The palette's own keys: the arrows move, Enter runs the lit row, Escape closes.
    pub fn palette_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.palette_found().len();
        let Some(p) = &mut self.palette else { return };
        match key {
            "down" if n > 0 => p.active = (p.active + 1) % n,
            "up" if n > 0 => p.active = (p.active + n - 1) % n,
            "enter" | "escape" => {
                let at = p.active;
                let act = (key == "enter")
                    .then(|| self.palette_found().into_iter().nth(at).map(|f| f.act))
                    .flatten();
                self.close_palette();
                Self::palette_settle(window, cx);
                if let Some(act) = act {
                    self.run(act, window, cx);
                }
            }
            _ => {}
        }
    }

    pub fn palette_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let p = self.palette.as_ref()?;
        let found = self.palette_found();
        let width = f32::from(window.viewport_size().width);
        // Over the search cell of the top bar; a narrow window centers it.
        let (left, panel) = if width <= 900. {
            (((width - 560.) / 2.).max(0.), width.min(560.))
        } else {
            let left = (355f32).max(width / 2. - 280.);
            (left, (560f32).min(width - 355.))
        };
        let kbd = |word: &'static str| {
            div()
                .flex_none()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t.rule_strong))
                .font_family("JetBrains Mono")
                .text_size(px(11.))
                .text_color(rgb(t.text_2))
                .child(word)
        };
        // The lit row comes into sight when the arrows or new text move it.
        if p.seen.replace(Some(p.active)) != Some(p.active) {
            p.scroll.scroll_to_item(p.active);
        }
        // `position: fixed; inset: 0` covers the page. The page starts under
        // the window's own title bar and the menu bar.
        let top = self.title_h() + self.menu_bar_height();
        // A short window keeps the list inside the page.
        let page = f32::from(window.viewport_size().height) - top;
        let room = (page - 48. - 32. - 16.).clamp(40., 400.);
        let active = p.active;
        let mut list = div()
            .id("sw-list")
            .role(gpui::Role::ListBox)
            .aria_label(i18n::tr("switcher.matches"))
            // The focused Kit editor is a sibling. GPUI only forwards focus
            // from ancestors, so also link the list to its active option.
            .a11y_synthetic_children(move |builder| {
                let list = builder.parent_node();
                if let Some(&option) = list.children().get(active) {
                    list.set_active_descendant(option);
                }
            })
            .max_h(px(room))
            .track_scroll(&p.scroll)
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if found.is_empty() {
            list = list.child(
                div()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .text_color(rgb(t.text_3))
                    .child(i18n::tr("switcher.noMatch")),
            );
        }
        for (i, f) in found.into_iter().enumerate() {
            let on = i == active;
            let dot = f.state.map(|s| match s {
                SessionState::Waiting => t.waiting,
                SessionState::Working => t.working,
                SessionState::Done => t.done,
                SessionState::Idle => t.text_dim,
            });
            // `.state`: a session's state word has the color of its state.
            let word = f.state.map_or(t.text_3, |s| match s {
                SessionState::Waiting => t.waiting_text,
                SessionState::Working => t.working,
                SessionState::Done => t.done,
                SessionState::Idle => t.text_dim,
            });
            list = list.child(
                div()
                    .id(("sw-row", i))
                    .role(gpui::Role::ListBoxOption)
                    .aria_selected(on)
                    .when(on, |d| d.aria_active_descendant())
                    .when(window.is_a11y_active(), |d| {
                        // Classic names the option from its visible text in row order.
                        let name = [f.kind, &f.primary, &f.secondary, &f.meta]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        d.aria_label(name)
                    })
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .cursor_pointer()
                    .relative()
                    // `.sw-row:hover`: the hover step under the pointer.
                    .when(!on, |d| d.hover(|s| s.bg(t.hover())))
                    // The lit row: a tint and a 3px bar. The rule under it keeps its color.
                    .when(on, |d| {
                        d.bg(rgba_of(f.color, 0.15)).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.))
                                .bg(rgb(f.color)),
                        )
                    })
                    .child(div().size(px(8.)).flex_none().bg(rgb(f.color)))
                    .child(
                        div()
                            .w(px(72.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(11.))
                            .text_color(rgb(word))
                            .children(dot.map(|c| div().size(px(8.)).flex_none().bg(rgb(c))))
                            .child(f.kind),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family("JetBrains Mono")
                            .text_color(rgb(t.text))
                            .child(f.primary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .child(f.secondary),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(t.text_dim))
                            .child(f.meta),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if let Some(p) = &mut this.palette {
                            p.active = i;
                        }
                        this.palette_key("enter", window, cx);
                        cx.notify();
                    })),
            );
        }
        let hint = |keys: Vec<&'static str>, word: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(keys.into_iter().map(kbd))
                .child(word)
        };
        let query = div()
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .bg(rgb(t.bg_raised))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(14.))
            .child(self.input_el(
                crate::inputs::PALETTE,
                crate::inputs::Look {
                    mono: false,
                    size: 14.,
                    medium: false,
                },
                t.text,
                i18n::tr("switcher.search"),
                window,
                cx,
            ))
            .child(kbd("Esc"));
        let foot = div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(16.))
            .px(px(16.))
            .border_t_1()
            .border_color(rgb(t.rule))
            .text_size(px(11.))
            .text_color(rgb(t.text_3))
            .child(hint(vec!["↑", "↓"], i18n::tr("switcher.move")))
            .child(hint(vec!["Enter"], i18n::tr("switcher.focus")))
            .child(hint(vec!["Esc"], i18n::tr("switcher.close")));
        Some(
            Shell {
                view: cx.entity(),
                focus: stop(HOST, cx),
                t,
                title: i18n::tr("switcher.title"),
                content: vec![
                    query.into_any_element(),
                    div()
                        .relative()
                        .child(list)
                        .child(self.overlay_scrollbar(&p.scroll))
                        .into_any_element(),
                    foot.into_any_element(),
                ],
                top,
                left,
                width: panel,
            }
            .into_any_element(),
        )
    }
}

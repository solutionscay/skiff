//! The command list of the menu bar and the palette, and the palette, as
//! `app/commands.ts` and `ui/switcher.ts` do them. The list has the desktop
//! app's commands that this client has, in its order.
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use skiff_core::session::{SessionInfo, SessionState};

use super::{Act, Cmd, Entry, Found, Palette, fuzzy, key_label};
use crate::{Workspace, tree::rgba_of};

impl Workspace {
    /// `commands`: the commands of the menu bar and the palette, in menu
    /// order: the section, the words, the key, what it runs, and whether it
    /// can run now. A command that cannot run shows greyed out in its menu,
    /// and the palette leaves it out.
    pub fn commands(&self) -> Vec<Cmd> {
        let s = self.key_session().and_then(|id| self.find(&id));
        let shown = self
            .active
            .as_ref()
            .is_some_and(|a| self.shown_ids().contains(a));
        let live = self.live();
        let named = s.is_some_and(|i| {
            let info = &self.screens[i].info;
            !info.coordinator && info.skipper.is_none()
        });
        let grouped = self
            .active
            .as_ref()
            .is_some_and(|a| self.shown_group().is_some() && self.shown_ids().contains(a));
        // `currentProject`: the project the keys act on.
        let project = self
            .key_project()
            .and_then(|n| self.projects.iter().find(|p| p.name == n));
        let has_project = project.is_some();
        let name = project.map(|p| p.name.clone()).unwrap_or_default();
        let admiral = if self.admiral().is_some() {
            "Show"
        } else {
            "Start"
        };
        let cmd = |section: &'static str,
                   words: &str,
                   key: Option<&'static str>,
                   act: Act,
                   on: bool|
         -> Cmd { (section, words.to_owned(), key, act, on) };
        let mut cmds: Vec<Cmd> = vec![
            cmd(
                "File",
                "New session…",
                Some("t"),
                Act::Key("t"),
                !live && self.target_worktree().is_some(),
            ),
            cmd(
                "File",
                "New worktree…",
                Some("n"),
                Act::Key("n"),
                !live
                    && project.is_some_and(|p| {
                        p.kind != skiff_core::project::ProjectKind::Folder && p.error.is_none()
                    }),
            ),
            cmd("File", "Add project…", Some("o"), Act::Key("o"), !live),
            cmd(
                "File",
                "Open closed project",
                None,
                Act::ClosedMenu,
                !live && !self.closed.is_empty(),
            ),
            cmd(
                "File",
                "Project menu…",
                None,
                Act::ProjectMenu(name.clone()),
                has_project,
            ),
            cmd(
                "File",
                "Close project",
                None,
                Act::AskCloseProject(name.clone()),
                has_project && !live,
            ),
            cmd(
                "File",
                "Remove project…",
                None,
                Act::AskRemoveProject(name),
                has_project && !live,
            ),
            cmd("File", "New workspace…", None, Act::WorkspaceNew, !live),
            cmd("File", "Open workspace…", None, Act::WorkspaceChoose, !live),
            cmd(
                "File",
                "Open recent workspace",
                None,
                Act::WorkspaceRecent,
                !live,
            ),
            cmd(
                "File",
                "Edit workspace…",
                None,
                Act::WorkspaceEdit,
                !live && self.workspace.is_some(),
            ),
            cmd(
                "File",
                "Show all projects",
                None,
                Act::WorkspaceClose,
                self.workspace.is_some(),
            ),
            cmd("File", "Settings", Some(","), Act::Settings, true),
            cmd("File", "Quit", Some("q"), Act::Quit, true),
            cmd("Edit", "Copy", Some("c"), Act::Key("c"), s.is_some()),
            cmd("Edit", "Paste", Some("v"), Act::Key("v"), s.is_some()),
            cmd(
                "Edit",
                "Rename session",
                Some("r"),
                Act::Key("r"),
                named && !live,
            ),
            cmd(
                "Edit",
                "End session…",
                Some("k"),
                Act::Key("k"),
                s.is_some() && !live,
            ),
            cmd("View", "Command palette", Some("p"), Act::Key("p"), true),
            cmd("View", "Next session", Some("down"), Act::Key("down"), true),
            cmd("View", "Previous session", Some("up"), Act::Key("up"), true),
            cmd(
                "View",
                "Main worktree",
                Some("home"),
                Act::Key("home"),
                true,
            ),
            cmd(
                "View",
                "Add pane right…",
                Some("d"),
                Act::Key("d"),
                shown && !live,
            ),
            cmd(
                "View",
                "Add pane below…",
                Some("s"),
                Act::Key("s"),
                shown && !live,
            ),
            cmd(
                "View",
                "Remove from group",
                Some("w"),
                Act::Key("w"),
                grouped && !live,
            ),
        ];
        // `groupCloseEntries`: Ungroup and Kill all sessions…, for the group on screen.
        if let Some(g) = self.shown_group() {
            for e in self.group_close_items(g) {
                if let Entry::Item(i) = e {
                    cmds.push(("View", i.label, None, i.act, !i.disabled));
                }
            }
        }
        cmds.extend([
            cmd(
                "View",
                "Usage",
                None,
                Act::SettingsTab(crate::settings::Tab::Usage),
                true,
            ),
            cmd("View", "Next waiting", Some("j"), Act::Key("j"), true),
            cmd(
                "View",
                &format!("{admiral} {}", self.main_name),
                Some("l"),
                Act::Admiral,
                self.admiral().is_some() || !live,
            ),
            cmd(
                "View",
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
                "Back to last session",
                Some("b"),
                Act::Key("b"),
                self.previous.is_some(),
            ),
            cmd(
                "View",
                if self.focus_mode {
                    "Leave focus mode"
                } else {
                    "Focus mode"
                },
                Some("e"),
                Act::Key("e"),
                self.focus_mode || shown,
            ),
            cmd(
                "View",
                if self.maximized.is_some() {
                    "Restore pane"
                } else {
                    "Maximize pane"
                },
                Some("enter"),
                Act::Key("enter"),
                self.maximized.is_some() || shown,
            ),
            cmd("View", "Bigger text", Some("="), Act::Key("="), s.is_some()),
            cmd(
                "View",
                "Smaller text",
                Some("-"),
                Act::Key("-"),
                s.is_some(),
            ),
            cmd(
                "View",
                "Reset text size",
                Some("0"),
                Act::Key("0"),
                s.is_some(),
            ),
            cmd(
                "View",
                "Bigger app text",
                Some("app-font-bigger"),
                Act::AppFont(1),
                true,
            ),
            cmd(
                "View",
                "Smaller app text",
                Some("app-font-smaller"),
                Act::AppFont(-1),
                true,
            ),
            cmd(
                "View",
                "Reset app text size",
                Some("app-font-reset"),
                Act::AppFont(0),
                true,
            ),
            cmd(
                "Help",
                "Keyboard shortcuts",
                Some("f1"),
                Act::Shortcuts,
                true,
            ),
            cmd("Help", "Report an issue", None, Act::ReportIssue, true),
            cmd("Help", "About Skiff", None, Act::About, true),
        ]);
        cmds
    }

    pub fn palette_items(&self) -> Vec<Found> {
        let t = self.tokens;
        let command = |section: &str, primary: String, meta: String, act: Act| Found {
            kind: "command",
            state: None,
            color: t.text_3,
            text: format!("{section} {primary}"),
            primary,
            secondary: section.to_owned(),
            meta,
            act,
        };
        let mut out: Vec<Found> = Vec::new();
        for (section, label, key, act, on) in self.commands() {
            if !on || act == Act::Key("p") {
                continue;
            }
            // A command with a flyout lists each item of the flyout.
            let leaves: Option<Vec<(String, Act)>> = match act {
                Act::ClosedMenu => Some(
                    self.closed
                        .iter()
                        .map(|p| (p.name.clone(), Act::OpenClosed(p.name.clone())))
                        .collect(),
                ),
                Act::WorkspaceRecent => Some(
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
        // Sessions: the ones that wait first, then the latest output.
        let mut order: Vec<usize> = (0..self.screens.len()).collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (&self.screens[a].info, &self.screens[b].info);
            let rank = |s: &SessionInfo| match s.state {
                SessionState::Waiting => 0,
                SessionState::Working => 1,
                SessionState::Idle => 2,
                SessionState::Done => 3,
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
                None => format!("other / {}", s.cwd.display()),
            };
            let word = match s.state {
                SessionState::Waiting => "waiting",
                SessionState::Working => "working",
                SessionState::Idle => "idle",
                SessionState::Done => "done",
            };
            let primary = self.session_label(i);
            out.push(Found {
                kind: word,
                state: Some(s.state),
                color: self.project_color(place.map(|pl| &self.projects[pl.project])),
                text: format!("{whereabouts} {primary} {word}"),
                primary,
                secondary: whereabouts,
                meta: if matches!(s.state, SessionState::Waiting | SessionState::Idle) {
                    word.to_owned()
                } else {
                    String::new()
                },
                act: Act::Show(s.id.clone()),
            });
        }
        for p in &self.closed {
            let primary = format!("Open project: {}", p.name);
            out.push(Found {
                kind: "command",
                state: None,
                color: self.project_color(Some(p)),
                text: format!("{primary} closed"),
                primary,
                secondary: "closed".to_owned(),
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
                    kind: "worktree",
                    state: None,
                    color: self.project_color(Some(p)),
                    text: format!("{} / {branch} worktree", p.name),
                    primary: branch,
                    secondary: p.name.clone(),
                    meta: format!("{n} session{}", if n == 1 { "" } else { "s" }),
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
        self.menu = None;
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
        // A short window keeps the list inside it.
        let room = (f32::from(window.viewport_size().height) - 48. - 32. - 16.).clamp(40., 400.);
        let mut list = div()
            .id("sw-list")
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
                    .child("No match"),
            );
        }
        for (i, f) in found.into_iter().enumerate() {
            let on = i == p.active;
            let dot = f.state.map(|s| match s {
                SessionState::Waiting => t.waiting,
                SessionState::Working => t.working,
                SessionState::Done => t.done,
                SessionState::Idle => t.text_dim,
            });
            list = list.child(
                div()
                    .id(("sw-row", i))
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
                            .text_color(rgb(t.text_3))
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
        Some(
            div()
                .id("switcher")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba_of(t.bg_deep, 0.7))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_palette();
                        Self::palette_settle(window, cx);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("sw-panel")
                        .absolute()
                        .top_0()
                        .left(px(left))
                        .w(px(panel))
                        .flex()
                        .flex_col()
                        .bg(rgb(t.bg_panel))
                        .border_1()
                        .border_t_0()
                        .border_color(rgb(t.rule_strong))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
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
                                    "Jump to project, worktree, or session",
                                    window,
                                    cx,
                                ))
                                .child(kbd("Esc")),
                        )
                        .child(list)
                        .child(
                            div()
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
                                .child(hint(vec!["↑", "↓"], "move"))
                                .child(hint(vec!["Enter"], "focus"))
                                .child(hint(vec!["Esc"], "close")),
                        ),
                )
                .into_any_element(),
        )
    }
}

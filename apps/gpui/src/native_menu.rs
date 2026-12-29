//! The app's menus: File, Edit, View and Help, as `app/commands.ts` lists
//! them and as `native_menu.rs` and `header_bar.rs` of the desktop app show
//! them. macOS gets the system menu bar. Linux has no system menu to give
//! them to, so the window draws them: a menu bar over the top bar, or the
//! main menu of the header bar's button. F10 opens them. While a menu is
//! open it has the keys and the pointer, and nothing reaches a terminal.
use gpui::{
    Action, AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Stateful, Styled, Window, anchored,
    deferred, div, prelude::FluentBuilder, px, relative, rgb, svg,
};

use crate::{
    Workspace, icons,
    keys::label_of,
    settings::Tab,
    tree::rgba_of,
    ui::{Act, Entry},
};

const ISSUES_URL: &str = "https://github.com/solutionscay/skiff/issues/new";
/// The height of the menu bar.
pub const BAR_H: f32 = 28.;

/// What a menu item runs.
#[derive(Clone)]
pub enum Run {
    Act(Act),
    /// Bigger, smaller or reset app text.
    AppFont(i32),
    /// Help › Open projects.toml.
    OpenConfig,
    ReportIssue,
    Hide,
    HideOthers,
    ShowAll,
    /// The command has no code in this client. The item shows, and it is off.
    Missing,
}

#[derive(Clone)]
pub struct MenuItem {
    label: String,
    /// The key of its action, as the keymap has it now.
    key: String,
    on: bool,
    run: Run,
    /// A submenu: its items open beside this one, and the item itself runs nothing.
    sub: Option<Vec<Node>>,
}

#[derive(Clone)]
pub enum Node {
    Sep,
    Item(MenuItem),
}

/// The open menu. The root holds File, Edit, View and Help.
pub struct Open {
    root: Vec<Node>,
    /// The root shows as a list: the main menu of the header bar. Else it is the menu bar.
    list: bool,
    /// The open submenus from the root: the item's place in each list.
    path: Vec<usize>,
    /// The lit item of the last open list.
    lit: Option<usize>,
}

fn live(list: &[Node]) -> Vec<usize> {
    list.iter()
        .enumerate()
        .filter(|(_, n)| matches!(n, Node::Item(i) if i.on))
        .map(|(i, _)| i)
        .collect()
}

impl Open {
    /// The list `depth` submenus down the path.
    fn list_at(&self, depth: usize) -> &[Node] {
        let mut list = &self.root[..];
        for &i in self.path.iter().take(depth) {
            match list.get(i) {
                Some(Node::Item(MenuItem { sub: Some(sub), .. })) => list = sub,
                _ => return &[],
            }
        }
        list
    }

    fn last(&self) -> &[Node] {
        self.list_at(self.path.len())
    }

    /// The submenus that stay open: the menu bar always shows one of its menus.
    fn base(&self) -> usize {
        if self.list { 0 } else { 1 }
    }

    fn lit_item(&self) -> Option<&MenuItem> {
        match self.last().get(self.lit?) {
            Some(Node::Item(i)) => Some(i),
            _ => None,
        }
    }

    /// Up and Down: the next item that can run, wrapping.
    fn step(&mut self, up: bool) {
        let live = live(self.last());
        if live.is_empty() {
            return;
        }
        let at = self.lit.and_then(|l| live.iter().position(|i| *i == l));
        let next = match (at, up) {
            (None, false) => 0,
            (None, true) => live.len() - 1,
            (Some(i), false) => (i + 1) % live.len(),
            (Some(i), true) => (i + live.len() - 1) % live.len(),
        };
        self.lit = Some(live[next]);
    }

    /// Opens the lit item's submenu, with its first item lit. False: it has none.
    fn enter(&mut self) -> bool {
        let Some(lit) = self.lit else { return false };
        if !self.lit_item().is_some_and(|i| i.on && i.sub.is_some()) {
            return false;
        }
        self.path.push(lit);
        self.lit = live(self.last()).first().copied();
        true
    }

    /// The menu bar's next or previous menu, with its first item lit.
    fn turn(&mut self, back: bool) {
        let n = self.root.len();
        if self.list || n == 0 {
            return;
        }
        let at = self.path.first().copied().unwrap_or(0);
        self.path = vec![if back { (at + n - 1) % n } else { (at + 1) % n }];
        self.lit = live(self.last()).first().copied();
    }

    /// The pointer on item `n` of the list at `depth`. True: something changed.
    fn point_at(&mut self, depth: usize, n: usize) -> bool {
        let before = (self.path.clone(), self.lit);
        let (on, sub) = match self.list_at(depth).get(n) {
            Some(Node::Item(i)) => (i.on, i.sub.is_some()),
            _ => (false, false),
        };
        if self.path.get(depth) == Some(&n) {
            // On the item of an open submenu: the submenu stays, with nothing lit.
            self.path.truncate(depth + 1);
            self.lit = None;
        } else {
            self.path.truncate(depth);
            if on && sub {
                self.path.push(n);
                self.lit = None;
            } else {
                self.lit = on.then_some(n);
            }
        }
        before != (self.path.clone(), self.lit)
    }
}

fn leaf(label: &str, action: &str, run: Run, on: bool) -> Node {
    Node::Item(MenuItem {
        label: label.to_owned(),
        key: if action.is_empty() {
            String::new()
        } else {
            label_of(action)
        },
        on,
        run,
        sub: None,
    })
}

fn sub(label: &str, on: bool, items: Vec<Node>) -> Node {
    Node::Item(MenuItem {
        label: label.to_owned(),
        key: String::new(),
        on,
        run: Run::Missing,
        sub: Some(items),
    })
}

/// A menu's entries as submenu items: a head shows as an item that is off.
fn from_entries(entries: Vec<Entry>) -> Vec<Node> {
    entries
        .into_iter()
        .map(|e| match e {
            Entry::Sep => Node::Sep,
            Entry::Head(words) => leaf(&words, "", Run::Missing, false),
            Entry::Item(i) => leaf(&i.label, "", Run::Act(i.act), !i.disabled),
        })
        .collect()
}

impl Workspace {
    /// File, Edit, View and Help with the items, the order and the blocks of
    /// `drafts()` and `BREAK_BEFORE` in commands.ts. An item this client has
    /// takes its action and its state from the command list.
    pub fn native_menus(&self) -> Vec<(&'static str, Vec<Node>)> {
        let have = self.commands();
        let live = self.live();
        // A command of the list, by its words: the first of `labels` that the
        // list has. A command the list lacks runs `or`, when it is on.
        let cmd_or = |labels: &[&str], action: &str, or: Run, on: bool| -> Node {
            match have.iter().find(|c| labels.contains(&c.1.as_str())) {
                Some((_, label, _, act, on)) => leaf(label, action, Run::Act(act.clone()), *on),
                None => leaf(labels[0], action, or, on),
            }
        };
        let cmd = |labels: &[&str], action: &str| cmd_or(labels, action, Run::Missing, false);
        let on_of = |label: &str| have.iter().any(|c| c.1 == label && c.4);
        let project = self.key_project().filter(|_| !live);
        let for_project = |label: &str, act: fn(String) -> Act| match &project {
            Some(name) => cmd_or(&[label], "", Run::Act(act(name.clone())), true),
            None => cmd(&[label], ""),
        };
        let closed: Vec<Node> = if self.closed.is_empty() {
            vec![leaf("No closed projects", "", Run::Missing, false)]
        } else {
            self.closed
                .iter()
                .map(|p| {
                    sub(
                        &p.name,
                        true,
                        vec![
                            leaf("Open", "", Run::Act(Act::OpenClosed(p.name.clone())), true),
                            leaf(
                                "Remove…",
                                "",
                                Run::Act(Act::AskRemoveProject(p.name.clone())),
                                true,
                            ),
                        ],
                    )
                })
                .collect()
        };
        let file = vec![
            cmd(&["New session…"], "new-session"),
            cmd(&["New worktree…"], "new-worktree"),
            cmd(&["Add project…"], "add-project"),
            sub("Open closed project", on_of("Open closed project"), closed),
            Node::Sep,
            for_project("Project menu…", Act::ProjectMenu),
            for_project("Close project", Act::AskCloseProject),
            for_project("Remove project…", Act::AskRemoveProject),
            Node::Sep,
            cmd(&["New workspace…"], ""),
            cmd(&["Open workspace…"], ""),
            sub(
                "Open recent workspace",
                on_of("Open recent workspace"),
                from_entries(self.workspace_entries()),
            ),
            cmd(&["Edit workspace…"], ""),
            cmd(&["Show all projects"], ""),
            Node::Sep,
            cmd_or(&["Files…"], "images", Run::Missing, false),
            Node::Sep,
            cmd(&["Settings"], "settings"),
            cmd(&["Quit"], "quit"),
        ];
        let edit = vec![
            cmd(&["Copy"], "copy"),
            cmd(&["Paste"], "paste"),
            cmd_or(
                &["Settings › Files…"],
                "images-gallery",
                Run::Act(Act::SettingsTab(Tab::Files)),
                true,
            ),
            cmd_or(&["Find…"], "find", Run::Missing, false),
            Node::Sep,
            cmd(&["Rename session"], "rename"),
            cmd_or(&["Session theme…"], "theme", Run::Missing, false),
            cmd(&["End session…"], "end-session"),
        ];
        let mut view = vec![
            cmd(&["Command palette"], "palette"),
            cmd(&["Next session"], "session-next"),
            cmd(&["Previous session"], "session-prev"),
            cmd(&["Main worktree"], "list-main"),
            Node::Sep,
            cmd(&["Add pane right…"], "split-right"),
            cmd(&["Add pane below…"], "split-down"),
            cmd(&["Remove from group", "Close the split"], "close-pane"),
        ];
        // The group's own close items come after Remove from group.
        for (_, label, _, act, on) in &have {
            if matches!(act, Act::Ungroup(_) | Act::AskKillGroup(_)) {
                view.push(leaf(label, "", Run::Act(act.clone()), *on));
            }
        }
        let name = &self.main_name;
        view.extend([
            cmd_or(&["Mission control"], "mission-control", Run::Missing, false),
            cmd_or(
                &["Usage"],
                "usage",
                Run::Act(Act::SettingsTab(Tab::Usage)),
                true,
            ),
            Node::Sep,
            cmd(&["Next waiting"], "next-waiting"),
            cmd(
                &[&format!("Show {name}"), &format!("Start {name}")],
                "skiff-agent",
            ),
            cmd(&["Show tree", "Show Skippers"], "sidebar-view"),
            cmd_or(
                &["Show Ledger", "Hide Ledger"],
                "ledger",
                Run::Missing,
                false,
            ),
            cmd_or(&["Next child"], "child-next", Run::Missing, false),
            cmd_or(&["Previous child"], "child-prev", Run::Missing, false),
            cmd(&["Back to last session"], "back"),
            Node::Sep,
            cmd(&["Focus mode", "Leave focus mode"], "focus-mode"),
            cmd(&["Maximize pane", "Restore pane"], "maximize"),
            Node::Sep,
            cmd(&["Bigger text"], "font-bigger"),
            cmd(&["Smaller text"], "font-smaller"),
            cmd(&["Reset text size"], "font-reset"),
            cmd_or(
                &["Bigger app text"],
                "app-font-bigger",
                Run::AppFont(1),
                true,
            ),
            cmd_or(
                &["Smaller app text"],
                "app-font-smaller",
                Run::AppFont(-1),
                true,
            ),
            cmd_or(
                &["Reset app text size"],
                "app-font-reset",
                Run::AppFont(0),
                true,
            ),
        ]);
        let help = vec![
            cmd(&["Keyboard shortcuts"], "shortcuts"),
            Node::Sep,
            cmd_or(&["Open projects.toml"], "", Run::OpenConfig, true),
            cmd_or(&["Install skiff command…"], "", Run::Missing, false),
            cmd_or(
                &["Start latency trace", "Stop latency trace"],
                "",
                Run::Missing,
                false,
            ),
            cmd_or(&["Copy latency report"], "", Run::Missing, false),
            cmd_or(&["Report an issue"], "", Run::ReportIssue, true),
            Node::Sep,
            cmd_or(&["Check for updates…"], "", Run::Missing, false),
            cmd(&["About Skiff"], ""),
        ];
        vec![
            ("File", file),
            ("Edit", edit),
            ("View", view),
            ("Help", help),
        ]
    }

    /// The menus can open: nothing that asks or takes text is over the window.
    pub fn bar_free(&self) -> bool {
        self.confirm.is_none()
            && self.ctx.is_none()
            && self.prompt.is_none()
            && self.color.is_none()
            && self.opacity.is_none()
            && self.editing.is_none()
            && self.renaming.is_none()
            && self.info.is_none()
            && self.palette.is_none()
            && self.input_focus.is_none()
    }

    /// Opens the menus. `menu`: that menu of File, Edit, View and Help.
    /// `first`: its first item is lit, as a key opens it. The keys and the
    /// current row stay as they are: the menu gives the keys back when it closes.
    pub fn bar_open(&mut self, menu: Option<usize>, first: bool) {
        let root: Vec<Node> = self
            .native_menus()
            .into_iter()
            .map(|(title, items)| sub(title, true, items))
            .collect();
        // With the bars hidden, and with the header bar, the menus are one list.
        let list = self.menu_now != "menu-bar" || self.modes_on();
        let mut open = Open {
            root,
            list,
            path: Vec::new(),
            lit: None,
        };
        match menu {
            Some(n) => open.path.push(n.min(3)),
            None if !list => open.path.push(0),
            None => {}
        }
        if first {
            open.lit = live(open.last()).first().copied();
        }
        self.menu = None;
        self.ctx = None;
        self.bar = Some(open);
    }

    /// `Act::BarMenu`: a menu of the bar by its name. No name: the main menu.
    pub fn bar_menu(&mut self, name: &'static str, _at: Point<Pixels>) {
        let menu = ["File", "Edit", "View", "Help"]
            .iter()
            .position(|m| *m == name);
        self.bar_open(menu, true);
    }

    /// A key while a menu is open. The menu takes every key.
    pub fn bar_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.bar else { return };
        match key {
            "down" => open.step(false),
            "up" => open.step(true),
            "home" | "pageup" => {
                open.lit = None;
                open.step(false);
            }
            "end" | "pagedown" => {
                open.lit = None;
                open.step(true);
            }
            "right" => {
                if !open.enter() {
                    open.turn(false);
                }
            }
            "left" => {
                if open.path.len() > open.base() {
                    open.lit = open.path.pop();
                } else {
                    open.turn(true);
                }
            }
            "enter" | "space" => {
                if !open.enter()
                    && let Some(run) = open.lit_item().filter(|i| i.on).map(|i| i.run.clone())
                {
                    self.bar_run(run, window, cx);
                }
            }
            // Esc closes a submenu to its menu, then the menus.
            "escape" => {
                if open.path.len() > open.base() {
                    open.lit = open.path.pop();
                } else {
                    self.bar = None;
                }
            }
            "f10" => self.bar = None,
            _ => {}
        }
    }

    /// Runs a menu item. The menu closes first, so the action finds the keys
    /// and the current row as they were.
    pub fn bar_run(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        self.bar = None;
        match run {
            Run::Act(act) => self.run(act, window, cx),
            Run::AppFont(step) => self.font_key(step, true, cx),
            Run::OpenConfig => self.bg(
                cx,
                || {
                    skiff_core::open::open_default(&skiff_core::config::config_path())
                        .map_err(|e| e.to_string())
                },
                |this, result, _| {
                    if let Err(e) = result {
                        this.error = Some(e);
                    }
                },
            ),
            Run::ReportIssue => cx.open_url(ISSUES_URL),
            Run::Hide => cx.hide(),
            Run::HideOthers => cx.hide_other_apps(),
            Run::ShowAll => cx.unhide_other_apps(),
            Run::Missing => {}
        }
        cx.notify();
    }

    /// One list of the open menu, with the open submenu beside its item.
    fn bar_list(&self, open: &Open, depth: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let pc = self.project_color(None);
        let lit = if depth < open.path.len() {
            open.path.get(depth).copied()
        } else {
            open.lit
        };
        let mut list = div()
            .id(("bar-list", depth))
            .min_w(px(220.))
            .flex()
            .flex_col()
            .py(px(4.))
            .rounded(px(8.))
            .bg(rgb(t.bg_panel))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .shadow_lg()
            .occlude()
            .text_size(px(13.))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(t.text))
            // A press on the list's own edge does not close the menu.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (n, node) in open.list_at(depth).iter().enumerate() {
            let i = match node {
                Node::Sep => {
                    list = list.child(div().h(px(1.)).flex_none().my(px(4.)).bg(rgb(t.rule)));
                    continue;
                }
                Node::Item(i) => i,
            };
            let is_lit = lit == Some(n) && i.on;
            let has_sub = i.sub.is_some();
            let run = (i.on && !has_sub).then(|| i.run.clone());
            let mut row = div()
                .id(SharedString::from(format!("bar-item-{depth}-{n}")))
                .relative()
                .h(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(24.))
                .px(px(12.))
                .when(!i.on, |d| d.opacity(0.4))
                .when(is_lit, |d| {
                    d.bg(rgba_of(pc, 0.22))
                        .border_l_2()
                        .border_color(rgb(pc))
                        .pl(px(10.))
                })
                .child(div().flex_1().whitespace_nowrap().child(i.label.clone()))
                .when(!i.key.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .font_family("JetBrains Mono")
                            .text_size(px(11.))
                            .text_color(rgb(t.text_dim))
                            .child(i.key.clone()),
                    )
                })
                .when(has_sub, |d| {
                    d.child(
                        svg()
                            .path(icons::path("chevron"))
                            .size(px(14.))
                            .flex_none()
                            .text_color(rgb(t.text_dim))
                            .with_transformation(gpui::Transformation::rotate(gpui::radians(
                                -std::f32::consts::FRAC_PI_2,
                            ))),
                    )
                })
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.bar.as_mut().is_some_and(|o| o.point_at(depth, n)) {
                        cx.notify();
                    }
                }))
                // The release picks the item: a press on a menu's name, a
                // drag to the item and a release run it, as a click does.
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if let Some(run) = run.clone() {
                            this.bar_run(run, window, cx);
                        }
                    }),
                );
            if open.path.get(depth) == Some(&n) && has_sub {
                // The main menu hangs from the window's right edge: its submenus open to the left.
                let at = div().absolute().top(px(-5.));
                row = row.child(if open.list {
                    at.right(relative(1.)).child(self.bar_float(
                        open,
                        depth + 1,
                        gpui::Anchor::TopRight,
                        cx,
                    ))
                } else {
                    at.left(relative(1.)).child(self.bar_float(
                        open,
                        depth + 1,
                        gpui::Anchor::TopLeft,
                        cx,
                    ))
                });
            }
            list = list.child(row);
        }
        list.into_any_element()
    }

    /// A list of the open menu over the window, from the place of its parent.
    fn bar_float(
        &self,
        open: &Open,
        depth: usize,
        corner: gpui::Anchor,
        cx: &Context<Self>,
    ) -> AnyElement {
        deferred(
            anchored()
                .anchor(corner)
                .snap_to_window_with_margin(px(4.))
                .child(self.bar_list(open, depth, cx)),
        )
        .with_priority(3)
        .into_any_element()
    }

    /// The menu bar: File, Edit, View and Help over the top bar.
    pub fn menu_bar(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let open = self.bar.as_ref().filter(|o| !o.list);
        let at = open.and_then(|o| o.path.first().copied());
        div()
            .id("menu-bar")
            .h(px(BAR_H))
            .flex_none()
            .flex()
            .items_center()
            .px(px(8.))
            .bg(self.panel(t.frame))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(13.))
            .text_color(rgb(t.text_2))
            // A press on the bar beside the names closes the open menu.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.bar.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .children(
                ["File", "Edit", "View", "Help"]
                    .into_iter()
                    .enumerate()
                    .map(|(n, name)| {
                        let lit = at == Some(n);
                        div()
                            .id(("bar-menu", n))
                            .relative()
                            .h_full()
                            .flex()
                            .items_center()
                            .px(px(10.))
                            .rounded(px(4.))
                            .hover(|s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                            .when(lit, |d| d.bg(t.btn_fill()).text_color(rgb(t.text)))
                            .child(name)
                            // A press opens the menu. A press on the open menu's name closes it.
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let same = this
                                        .bar
                                        .as_ref()
                                        .is_some_and(|o| !o.list && o.path.first() == Some(&n));
                                    if same {
                                        this.bar = None;
                                    } else if this.bar.is_some() || this.bar_free() {
                                        this.bar_open(Some(n), false);
                                    }
                                    cx.notify();
                                }),
                            )
                            // With a menu open, the pointer on another name opens that menu.
                            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                if let Some(o) = &mut this.bar
                                    && !o.list
                                    && o.path.first() != Some(&n)
                                {
                                    o.path = vec![n];
                                    o.lit = None;
                                    cx.notify();
                                }
                            }))
                            .when_some(open.filter(|_| lit), |d, o| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(px(BAR_H - 1.))
                                        .left_0()
                                        .child(self.bar_float(o, 1, gpui::Anchor::TopLeft, cx)),
                                )
                            })
                    }),
            )
            .into_any_element()
    }

    /// The header bar's menu button, in the top bar: the main menu, with
    /// File, Edit, View and Help as its submenus.
    pub fn menu_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.tokens;
        let open = self.bar.as_ref().filter(|o| o.list);
        crate::ui::bar_button("open-menu", "menu", t.text_3, t.btn_fill())
            .relative()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if this.bar.take().is_none() && this.bar_free() {
                        this.bar_open(None, false);
                    }
                    cx.notify();
                }),
            )
            .when_some(open, |d, o| {
                d.child(
                    div()
                        .absolute()
                        .top(relative(1.))
                        .right(px(4.))
                        .child(self.bar_float(o, 0, gpui::Anchor::TopRight, cx)),
                )
            })
    }

    /// What the window adds while a menu is open: the layer that takes the
    /// pointer, and the main menu when no button is there to hold it.
    pub fn bar_view(&self, chrome: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let open = self.bar.as_ref()?;
        // The menu bar stays over the layer: its names take the pointer.
        let top = if open.list {
            0.
        } else {
            self.title_h() + BAR_H
        };
        // The button that holds the main menu: in the top bar, or in the window's own title bar.
        let held = self.menu_now != "menu-bar" && (chrome || self.header_in_title());
        Some(
            div()
                .id("bar-scrim")
                .absolute()
                .top(px(top))
                .left_0()
                .right_0()
                .bottom_0()
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                    this.bar = None;
                    cx.notify();
                }))
                .when(open.list && !held, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(self.title_h() + 8.))
                            .right(px(8.))
                            .child(self.bar_float(open, 0, gpui::Anchor::TopRight, cx)),
                    )
                })
                .into_any_element(),
        )
    }

    /// A menu that lost its bar closes: a mode hid the menu bar under it.
    pub fn bar_settle(&mut self) {
        if self.bar.as_ref().is_some_and(|o| !o.list) && self.modes_on() {
            self.bar = None;
        }
    }

    // ---- The system menu bar ----

    /// Gives the menus to the system's menu bar when they change. macOS has
    /// one. An item keeps the action it was sent with until the next change.
    pub fn system_menu_sync(&mut self, cx: &mut Context<Self>) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let mut menus = self.native_menus();
        // macOS puts About, Settings and Quit under the app's name.
        let mut app = Vec::new();
        for (label, mac) in [
            ("About Skiff", "About Skiff"),
            ("Settings", "Settings…"),
            ("Quit", "Quit Skiff"),
        ] {
            for (_, items) in &mut menus {
                if let Some(at) = items
                    .iter()
                    .position(|n| matches!(n, Node::Item(i) if i.label == label))
                    && let Node::Item(mut item) = items.remove(at)
                {
                    item.label = mac.to_owned();
                    app.push(Node::Item(item));
                }
            }
        }
        for (_, items) in &mut menus {
            tidy(items);
        }
        if app.len() == 3 {
            let quit = app.pop();
            let settings = app.pop();
            let mut items: Vec<Node> = app;
            items.push(Node::Sep);
            items.extend(settings);
            items.push(Node::Sep);
            items.push(leaf("Hide Skiff", "", Run::Hide, true));
            items.push(leaf("Hide Others", "", Run::HideOthers, true));
            items.push(leaf("Show All", "", Run::ShowAll, true));
            items.push(Node::Sep);
            items.extend(quit);
            menus.insert(0, ("Skiff", items));
        }
        let mut runs = Vec::new();
        let mut sent = String::new();
        let menus: Vec<gpui::Menu> = menus
            .iter()
            .map(|(title, items)| system_menu(title, false, items, &mut runs, &mut sent))
            .collect();
        self.menu_runs = runs;
        if sent != self.menu_sent {
            self.menu_sent = sent;
            cx.defer(move |cx| cx.set_menus(menus));
        }
    }

    /// An item of the system menu bar, by its slot.
    pub fn menu_slot(&mut self, slot: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(run) = self.menu_runs.get(slot).cloned() {
            self.bar_run(run, window, cx);
        }
    }
}

/// No rule at a list's start or end, and no two rules together.
fn tidy(items: &mut Vec<Node>) {
    items.dedup_by(|a, b| matches!((a, b), (Node::Sep, Node::Sep)));
    while matches!(items.first(), Some(Node::Sep)) {
        items.remove(0);
    }
    while matches!(items.last(), Some(Node::Sep)) {
        items.pop();
    }
}

/// One menu of the system menu bar, or a submenu in one. Each item that
/// runs takes the next slot. `sent` gets the words and states, to see a change.
fn system_menu(
    title: &str,
    off: bool,
    items: &[Node],
    runs: &mut Vec<Run>,
    sent: &mut String,
) -> gpui::Menu {
    sent.push_str(&format!("[{title}:{off}"));
    let mut out = Vec::new();
    for node in items {
        let i = match node {
            Node::Sep => {
                sent.push('|');
                out.push(gpui::MenuItem::Separator);
                continue;
            }
            Node::Item(i) => i,
        };
        if let Some(children) = &i.sub {
            out.push(gpui::MenuItem::Submenu(system_menu(
                &i.label, !i.on, children, runs, sent,
            )));
            continue;
        }
        sent.push_str(&format!("{}:{};", i.label, i.on));
        // An item past the last slot shows, and it is off.
        let action = slot_action(runs.len());
        let disabled = !i.on || action.is_none();
        runs.push(i.run.clone());
        out.push(gpui::MenuItem::Action {
            name: i.label.clone().into(),
            action: action.unwrap_or_else(|| Box::new(Slot0)),
            os_action: None,
            checked: false,
            disabled,
        });
    }
    sent.push(']');
    gpui::Menu {
        name: title.to_owned().into(),
        items: out,
        disabled: off,
    }
}

/// The system menu bar names an item by a GPUI action. An action carries no
/// value here, so each item takes one of these, in menu order.
macro_rules! slots {
    ($($n:literal $name:ident),* $(,)?) => {
        gpui::actions!(skiff_menu, [$($name),*]);

        fn slot_action(n: usize) -> Option<Box<dyn Action>> {
            match n {
                $($n => Some(Box::new($name)),)*
                _ => None,
            }
        }

        /// The window runs the items of the system menu bar.
        pub fn slot_handlers<E: InteractiveElement>(el: E, cx: &Context<Workspace>) -> E {
            if !cfg!(target_os = "macos") {
                return el;
            }
            el$(.on_action(cx.listener(|this, _: &$name, window, cx| {
                this.menu_slot($n, window, cx)
            })))*
        }
    };
}

slots!(
0 Slot0, 1 Slot1, 2 Slot2, 3 Slot3, 4 Slot4, 5 Slot5,
    6 Slot6, 7 Slot7, 8 Slot8, 9 Slot9, 10 Slot10, 11 Slot11,
    12 Slot12, 13 Slot13, 14 Slot14, 15 Slot15, 16 Slot16, 17 Slot17,
    18 Slot18, 19 Slot19, 20 Slot20, 21 Slot21, 22 Slot22, 23 Slot23,
    24 Slot24, 25 Slot25, 26 Slot26, 27 Slot27, 28 Slot28, 29 Slot29,
    30 Slot30, 31 Slot31, 32 Slot32, 33 Slot33, 34 Slot34, 35 Slot35,
    36 Slot36, 37 Slot37, 38 Slot38, 39 Slot39, 40 Slot40, 41 Slot41,
    42 Slot42, 43 Slot43, 44 Slot44, 45 Slot45, 46 Slot46, 47 Slot47,
    48 Slot48, 49 Slot49, 50 Slot50, 51 Slot51, 52 Slot52, 53 Slot53,
    54 Slot54, 55 Slot55, 56 Slot56, 57 Slot57, 58 Slot58, 59 Slot59,
    60 Slot60, 61 Slot61, 62 Slot62, 63 Slot63, 64 Slot64, 65 Slot65,
    66 Slot66, 67 Slot67, 68 Slot68, 69 Slot69, 70 Slot70, 71 Slot71,
    72 Slot72, 73 Slot73, 74 Slot74, 75 Slot75, 76 Slot76, 77 Slot77,
    78 Slot78, 79 Slot79, 80 Slot80, 81 Slot81, 82 Slot82, 83 Slot83,
    84 Slot84, 85 Slot85, 86 Slot86, 87 Slot87, 88 Slot88, 89 Slot89,
    90 Slot90, 91 Slot91, 92 Slot92, 93 Slot93, 94 Slot94, 95 Slot95,
);

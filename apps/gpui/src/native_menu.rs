//! The app's menus: File, Edit, View and Help, as `app/commands.ts` lists
//! them and as `native_menu.rs` and `header_bar.rs` of the desktop app show
//! them. macOS gets the system menu bar. Linux has no system menu to give
//! them to, so the window draws them: a menu bar over the top bar, or the
//! main menu of the header bar's button. F10 opens them. While a menu is
//! open it has the keys and the pointer, and nothing reaches a terminal.
//!
//! The items come from `Workspace::commands()`, by each command's name. GPUI
//! Kit places the lists: `Popup` under a menu's name or the button, and
//! `Positioner` beside the item of a submenu. A long list scrolls in the
//! window, with the Kit's `Scrollbar`.
use crate::i18n;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use gpui::{
    Action, Anchor, AnyElement, Bounds, Context, Div, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Role, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Task, Window,
    base::{Align, Placement, Popup, Positioner},
    canvas, deferred, div,
    prelude::FluentBuilder,
    px, rgb, svg,
};

use crate::{
    Workspace,
    controls::scrollbar,
    i18n::tr,
    icons,
    tree::rgba_of,
    ui::{Act, Cmd, Entry, key_label},
};

/// The height of the menu bar, as GTK draws the desktop app's: 24px and the rule under it.
pub const BAR_H: f32 = 25.;
/// The height of an item, as in GTK's menus, and the space above and under a list's items.
const ROW: f32 = 25.;
const PAD: f32 = 4.;
/// A list keeps this far from the window's edge.
const EDGE: f32 = 4.;
/// The pointer rests this long on another item before an open submenu closes.
/// It can cross that item on its way into the submenu.
const REST: Duration = Duration::from_millis(120);
/// Where a group of commands starts a new block in its menu: `BREAK_BEFORE` of commands.ts.
const BREAK_BEFORE: [&str; 13] = [
    "cmd.projectMenu",
    "cmd.newWorkspace",
    "cmd.images",
    "cmd.settings",
    "cmd.copy",
    "cmd.rename",
    "cmd.palette",
    "cmd.splitRight",
    "cmd.nextWaiting",
    "cmd.focusMode",
    "cmd.fontBigger",
    "cmd.openConfig",
    "cmd.checkUpdates",
];

/// What a menu item runs.
#[derive(Clone)]
pub enum Run {
    Act(Act),
    Hide,
    HideOthers,
    ShowAll,
}

#[derive(Clone)]
pub struct MenuItem {
    /// The command's name. Empty: an item of a submenu.
    id: &'static str,
    label: String,
    /// The key of its action, as the keymap has it now.
    key: String,
    token: Option<&'static str>,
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
    pub(crate) focus: gpui::FocusHandle,
    root: Vec<Node>,
    /// The Settings field whose selection the Edit menu acts on.
    field: Option<(String, gpui::FocusHandle)>,
    /// The root shows as a list: the main menu of the header bar. Else it is the menu bar.
    list: bool,
    /// The open submenus from the root: the item's place in each list.
    path: Vec<usize>,
    /// The lit item of the last open list.
    lit: Option<usize>,
    /// The scroll of each open list, by its depth.
    scroll: [ScrollHandle; 5],
    /// Where each item with a submenu shows: the path to its list, and its place.
    rows: Rc<RefCell<HashMap<(Vec<usize>, usize), Bounds<Pixels>>>>,
    /// The window's height, for the room a list has.
    high: Rc<Cell<f32>>,
    /// Where the pointer was at its last move. A move event at the same place
    /// is no move: a list drawn under a still pointer keeps its lit item.
    pointer: Option<Point<Pixels>>,
    /// The pointer is on this item of a list with an open submenu: the list's
    /// depth and the item. The submenu closes when the pointer rests there.
    rest: Option<(usize, usize, Task<()>)>,
    /// A key moved the lit item: its list brings it into sight.
    reveal: Cell<bool>,
}

fn live(list: &[Node]) -> Vec<usize> {
    list.iter()
        .enumerate()
        .filter(|(_, n)| matches!(n, Node::Item(i) if i.on))
        .map(|(i, _)| i)
        .collect()
}

/// The item of `list` that runs on `key`, in the list or in a submenu of it.
fn by_hint(list: &[Node], key: &str) -> Option<Run> {
    let items = || {
        list.iter().filter_map(|n| match n {
            Node::Item(i) if i.on => Some(i),
            _ => None,
        })
    };
    items()
        .find(|i| i.sub.is_none() && i.key == key)
        .map(|i| i.run.clone())
        .or_else(|| items().find_map(|i| by_hint(i.sub.as_deref()?, key)))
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

    /// The first item of the last list is lit.
    fn first(&mut self) {
        self.lit = live(self.last()).first().copied();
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
        self.first();
        true
    }

    /// Closes the last submenu. Its item is lit. False: no submenu is open.
    fn leave(&mut self) -> bool {
        if self.path.len() <= self.base() {
            return false;
        }
        self.lit = self.path.pop();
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
        self.first();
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

    /// The item a held key picks: one of the open lists first, the last list
    /// first. Then an item of a submenu that is not open.
    fn hint(&self, key: &str) -> Option<Run> {
        let open = (self.base()..=self.path.len()).rev();
        let shown = |depth: usize| {
            self.list_at(depth).iter().find_map(|n| match n {
                Node::Item(i) if i.on && i.sub.is_none() && i.key == key => Some(i.run.clone()),
                _ => None,
            })
        };
        open.clone()
            .find_map(shown)
            .or_else(|| by_hint(self.list_at(self.base()), key))
    }
}

fn leaf(label: &str, run: Run, on: bool) -> Node {
    Node::Item(MenuItem {
        id: "",
        label: label.to_owned(),
        key: String::new(),
        token: None,
        on,
        run,
        sub: None,
    })
}

fn sub(label: &str, on: bool, items: Vec<Node>) -> Node {
    Node::Item(MenuItem {
        id: "",
        label: label.to_owned(),
        key: String::new(),
        token: None,
        on,
        run: Run::Act(Act::Absent),
        sub: Some(items),
    })
}

/// A menu's entries as submenu items: a head shows as an item that is off.
fn from_entries(entries: Vec<Entry>) -> Vec<Node> {
    entries
        .into_iter()
        .map(|e| match e {
            Entry::Sep => Node::Sep,
            Entry::Head(words) => leaf(&words, Run::Act(Act::Absent), false),
            Entry::Item(i) => leaf(&i.label, Run::Act(i.act), !i.disabled),
        })
        .collect()
}

impl Workspace {
    /// Keep command availability and translated words identical for both
    /// menu presentations and the command palette.
    pub fn menu_commands(&self, commands: &mut [Cmd]) {
        use skiff_host_api::Capability;
        let can = |cap| !self.hosts.down && self.connection.selection_allowed(self.remote(), cap);
        // These open with the link down, as on a connected Host. Nothing is sent while it is down.
        let opens = |cap| self.hosts.down || self.connection.selection_allowed(self.remote(), cap);
        let lifecycle = can(Capability::session_lifecycle());
        let groups = can(Capability::session_groups());
        for cmd in commands {
            // Skipper groups belong to this client, even without a live session.
            if cmd.id == "cmd.rename" && self.current_skipper_group().is_some() {
                cmd.on = true;
                cmd.label = tr("gpui.skipperGroupRename").to_owned();
                cmd.section = tr("section.edit");
                continue;
            }
            cmd.on &= match cmd.id {
                "cmd.endSession" if self.tree_selection.has_empty_groups() => {
                    groups && (self.tree_selection.session_ids().is_empty() || lifecycle)
                }
                "cmd.newSession" | "cmd.rename" | "cmd.sessionTheme" | "cmd.endSession"
                | "group.killAll" => lifecycle,
                "cmd.splitRight" | "cmd.splitDown" => opens(Capability::session_lifecycle()),
                "cmd.removeFromGroup" | "group.ungroup" => groups,
                "cmd.missionControl" => opens(Capability::session_screen()),
                _ => true,
            };
            cmd.section = match cmd.section {
                "File" => tr("section.file"),
                "Edit" => tr("section.edit"),
                "View" => tr("section.view"),
                "Help" => tr("section.help"),
                _ => continue,
            };
            let key = match cmd.id {
                "cmd.startTrace" => continue,
                "cmd.showSkiffAgent" => {
                    let key = if self.admiral().is_some() {
                        "cmd.showSkiffAgent"
                    } else {
                        "cmd.startSkiffAgent"
                    };
                    cmd.label = crate::i18n::fill(tr(key), &[("name", &self.main_name)]);
                    continue;
                }
                "cmd.endSession" if !self.tree_selection.is_empty() => self.tree_selection.action_key(),
                "cmd.showTree" if !self.skippers_view => "cmd.showSkippers",
                "cmd.showLedger" if !self.ledger.folded => "cmd.hideLedger",
                "cmd.focusMode" if self.focus_mode => "cmd.leaveFocusMode",
                "cmd.maximize" if self.maximized.is_some() => "cmd.restore",
                "group.ungroup" => "menu.ungroup",
                "group.killAll" => "menu.killGroup",
                id => id,
            };
            cmd.label = tr(key).to_owned();
        }
    }

    /// The drawn bar shares the window with the panes and dialogs. It stays
    /// in focus mode and maximize, as the desktop app's menu bar does.
    pub fn menu_bar_height(&self) -> f32 {
        if !cfg!(target_os = "macos") && self.menu_now == "menu-bar" {
            BAR_H
        } else {
            0.
        }
    }

    /// File, Edit, View and Help: the command list, one menu for each
    /// section, with a rule where `BREAK_BEFORE` starts a block. An item
    /// takes its words, its key, its action and its state from its command.
    pub fn native_menus(&self) -> Vec<(&'static str, Vec<Node>)> {
        let mut menus: Vec<(&'static str, Vec<Node>)> = Vec::new();
        for Cmd {
            section,
            id,
            label,
            key,
            act,
            on,
        } in self.commands()
        {
            // The items of a command that opens a submenu.
            let items = match id {
                "cmd.openClosedProject" if self.closed.is_empty() => {
                    Some(vec![leaf(tr("closed.none"), Run::Act(Act::Absent), false)])
                }
                "cmd.openClosedProject" => Some(
                    self.closed
                        .iter()
                        .map(|p| {
                            let open = Act::OpenClosed(p.name.clone());
                            let remove = Act::AskRemoveProject(p.name.clone());
                            sub(
                                &p.name,
                                true,
                                vec![
                                    leaf(tr("menu.open"), Run::Act(open), true),
                                    leaf(tr("menu.removeAsk"), Run::Act(remove), true),
                                ],
                            )
                        })
                        .collect(),
                ),
                "cmd.openRecentWorkspace" => Some(from_entries(self.workspace_entries())),
                _ => None,
            };
            if menus.last().is_none_or(|m| m.0 != section) {
                menus.push((section, Vec::new()));
            } else if BREAK_BEFORE.contains(&id) {
                menus.last_mut().unwrap().1.push(Node::Sep);
            }
            menus.last_mut().unwrap().1.push(Node::Item(MenuItem {
                id,
                label,
                token: key,
                key: key.map(key_label).unwrap_or_default(),
                on: on || cfg!(target_os = "macos") && self.input_focus.is_some()
                    && matches!(id, "cmd.copy" | "cmd.paste"),
                run: Run::Act(act),
                sub: items,
            }));
        }
        menus
    }

    /// The menus can open: nothing that asks or takes text is over the window.
    pub fn bar_free(&self) -> bool {
        self.confirm.is_none()
            && self.ctx.is_none()
            && self.prompt.is_none()
            && self.color.is_none()
            && self.avatar.is_none()
            && self.opacity.is_none()
            && self.editing.is_none()
            && self.task_dialog.is_none()
            && self.renaming.is_none()
            && self.info.is_none()
            && self.palette.is_none()
            && (self.input_focus.is_none()
                || self.settings.is_some()
                    && self.input_focus.as_deref().is_some_and(|id| id.starts_with("set.")))
    }

    /// Opens the menus. `menu`: that menu of File, Edit, View and Help.
    /// `first`: its first item is lit, as a key opens it. The keys and the
    /// current row stay as they are: the menu gives the keys back when it closes.
    pub fn bar_open(
        &mut self,
        menu: Option<usize>,
        first: bool,
        window: &Window,
        cx: &Context<Self>,
    ) {
        if cfg!(target_os = "macos") {
            return;
        }
        let root: Vec<Node> = self
            .native_menus()
            .into_iter()
            .map(|(title, items)| sub(title, true, items))
            .collect();
        // With the header bar, the menus are one list.
        let list = self.menu_now != "menu-bar";
        // A pointer press outside a field clears input_focus before the button
        // runs. input_real still identifies the field with window focus.
        let field = self.bar.take().and_then(|menu| menu.field).or_else(|| {
            let id = self.input_real.as_ref()?;
            if self.settings.is_none() || !id.starts_with("set.") {
                return None;
            }
            Some((id.clone(), window.focused(cx)?))
        });
        if field.is_some() {
            self.input_focus = None;
        }
        let mut open = Open {
            focus: cx.focus_handle(),
            field,
            root,
            list,
            path: Vec::new(),
            lit: None,
            scroll: Default::default(),
            rows: Rc::default(),
            high: Rc::new(Cell::new(f32::MAX)),
            pointer: None,
            rest: None,
            reveal: Cell::new(first),
        };
        match menu {
            Some(n) => open.path.push(n.min(3)),
            None if !list => open.path.push(0),
            None => {}
        }
        if first {
            open.first();
        }
        self.ctx = None;
        self.bar = Some(open);
    }

    /// `Act::BarMenu`: a menu of the bar by its name. No name: the main menu.
    pub fn bar_menu(&mut self, name: &'static str, window: &Window, cx: &Context<Self>) {
        let menu = ["File", "Edit", "View", "Help"]
            .iter()
            .position(|m| *m == name);
        self.bar_open(menu, true, window, cx);
    }

    fn bar_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, handle)) = self.bar.take().and_then(|menu| menu.field)
            && self.settings.is_some()
            && self.inputs.contains_key(&id)
        {
            self.input_focus = Some(id);
            handle.focus(window, cx);
        }
    }

    /// A key while a menu is open. The menu takes every key.
    pub fn bar_key(&mut self, key: &str, hint: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.bar else { return };
        // The keys have the menu now: a pointer that rests changes nothing.
        open.rest = None;
        open.reveal.set(true);
        if !matches!(key, "enter" | "space" | "escape")
            && let Some(run) = open.hint(hint)
        {
            return self.bar_run(run, window, cx);
        }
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
                if !open.leave() {
                    open.turn(true);
                }
            }
            // Enter and Space pick the lit item, never an item by its key.
            "enter" | "space" => {
                if !open.enter()
                    && let Some(run) = open.lit_item().filter(|i| i.on).map(|i| i.run.clone())
                {
                    self.bar_run(run, window, cx);
                }
            }
            // Esc closes a submenu to its menu, then the menus.
            "escape" => {
                if !open.leave() {
                    self.bar_close(window, cx);
                }
            }
            "f10" => self.bar_close(window, cx),
            _ => {}
        }
    }

    /// Runs a menu item. The menu closes first, so the action finds the keys
    /// and the current row as they were.
    pub fn bar_run(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(run, Run::Act(Act::Shortcuts | Act::About)) {
            // Settings restores its stop when the sheet closes. Refocusing
            // its field now would take the keys from the opening sheet.
            self.bar = None;
        } else {
            self.bar_close(window, cx);
        }
        match run {
            Run::Act(Act::Shortcuts) if cfg!(target_os = "macos")
                && self.info == Some(crate::menubar::Info::Keys) =>
            {
                self.close_info();
            }
            Run::Act(Act::Settings) if cfg!(target_os = "macos") && self.settings.is_some() => {
                self.close_settings(window, cx);
            }
            Run::Act(Act::Settings) if cfg!(target_os = "macos") && self.mission.open => {
                self.app_key(",", window, cx);
            }
            Run::Act(act) => self.run(act, window, cx),
            Run::Hide => cx.hide(),
            Run::HideOthers => cx.hide_other_apps(),
            Run::ShowAll => cx.unhide_other_apps(),
        }
        cx.notify();
    }

    /// The pointer moved to `at`, on item `n` of the list at `depth`.
    fn bar_point(
        &mut self,
        depth: usize,
        n: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &mut self.bar else { return };
        if open.pointer.replace(at) == Some(at) {
            return;
        }
        // Another item of a list with an open submenu: the item is lit at
        // once, and the submenu closes when the pointer rests there.
        if open.path.len() > depth && open.path[depth] != n {
            if !matches!(open.rest, Some((d, i, _)) if (d, i) == (depth, n)) {
                let task = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(REST).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(open) = &mut this.bar
                            && let Some((depth, n, _task)) = open.rest.take()
                        {
                            open.point_at(depth, n);
                            cx.notify();
                        }
                    });
                });
                open.rest = Some((depth, n, task));
                cx.notify();
            }
            return;
        }
        let waited = open.rest.take().is_some();
        if open.point_at(depth, n) || waited {
            cx.notify();
        }
    }

    fn bar_toggle(
        &mut self,
        menu: Option<usize>,
        first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = self.bar.as_ref().is_some_and(|o| match menu {
            Some(n) => !o.list && o.path.first() == Some(&n),
            None => o.list,
        });
        if same {
            self.bar_close(window, cx);
        } else if self.bar.is_some() || self.bar_free() {
            self.bar_open(menu, first, window, cx);
        }
        cx.notify();
    }

    /// Resolve against the open menu so a second release cannot repeat a command.
    fn bar_pick(&mut self, depth: usize, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.bar else { return };
        if depth > open.path.len() {
            return;
        }
        let Some(Node::Item(item)) = open.list_at(depth).get(n) else {
            return;
        };
        if !item.on {
            return;
        }
        if item.sub.is_none() {
            let run = item.run.clone();
            return self.bar_run(run, window, cx);
        }
        open.rest = None;
        open.point_at(depth, n);
        open.first();
        open.reveal.set(true);
        cx.notify();
    }

    /// One list of the open menu, with its open submenu beside its item.
    fn bar_list(&self, open: &Open, depth: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let pc = self.project_color(None);
        // The item the pointer waits on is lit in place of the open submenu's item.
        let hot = open.rest.as_ref().filter(|r| r.0 == depth).map(|r| r.1);
        let lit = hot.or(if depth < open.path.len() {
            open.path.get(depth).copied()
        } else {
            open.lit
        });
        let handle = &open.scroll[depth.min(open.scroll.len() - 1)];
        if depth == open.path.len()
            && open.reveal.take()
            && let Some(n) = open.lit
        {
            handle.scroll_to_item(n);
        }
        let prefix: Vec<usize> = open.path.iter().take(depth).copied().collect();
        let room = (open.high.get() - 2. * EDGE - 2.).max(ROW + 2. * PAD);
        let mut rows = div()
            .id(("bar-rows", depth))
            .flex()
            .flex_col()
            .py(px(PAD))
            .max_h(px(room))
            .track_scroll(handle)
            .overflow_y_scroll();
        let owns_keys = depth == open.path.len();
        let mut active = None;
        let mut buttons = 0;
        for (n, node) in open.list_at(depth).iter().enumerate() {
            let i = match node {
                Node::Sep => {
                    rows = rows.child(div().h(px(1.)).flex_none().my(px(PAD)).bg(rgb(t.rule)));
                    continue;
                }
                Node::Item(i) => i,
            };
            let is_lit = lit == Some(n) && i.on;
            let has_sub = i.sub.is_some();
            if is_lit {
                active = Some(buttons);
            }
            buttons += 1;
            let shows = open.path.get(depth) == Some(&n) && has_sub;
            let id = SharedString::from(format!("bar-item-{depth}-{n}"));
            rows = rows.child(
                Self::menu_item_button(id, i.label.clone(), !i.on)
                    .when(has_sub, |d| d.aria_expanded(shows))
                    .when(is_lit && owns_keys, |d| d.aria_active_descendant())
                    .when(i.on, |d| {
                        Self::menu_activation(d, false, cx, move |this, _, window, cx| {
                            this.bar_pick(depth, n, window, cx);
                        })
                    })
                    .relative()
                    .h(px(ROW))
                    .flex_none()
                    .gap(px(24.))
                    .px(px(12.))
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
                        let known = open.rows.clone();
                        let key = (prefix.clone(), n);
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
                        // Where the item shows: its submenu opens beside it.
                        .child(
                            canvas(
                                move |bounds, window, _| {
                                    let was = known.borrow_mut().insert(key.clone(), bounds);
                                    if shows && was != Some(bounds) {
                                        window.request_animation_frame();
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, window, cx| {
                        this.bar_point(depth, n, e.position, window, cx);
                    }))
                    // A press opens a submenu at once.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(open) = &mut this.bar {
                                open.rest = None;
                                open.point_at(depth, n);
                                cx.notify();
                            }
                        }),
                    )
                    // The release picks the item: a press on a menu's name, a
                    // drag to the item and a release run it, as a click does.
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            if !has_sub {
                                this.bar_pick(depth, n, window, cx);
                            }
                        }),
                    ),
            );
        }
        let high = open.high.clone();
        let panel = Self::menu_surface(
            div().id(("bar-list", depth)),
            Role::Menu,
            owns_keys.then_some(&open.focus),
            active,
        );
        let panel = panel
            .relative()
            .min_w(px(220.))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(rgb(t.bg_panel))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .shadow_lg()
            .occlude()
            .text_size(px(13.))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(t.text))
            // A press on the list's own edge does not close the menu.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(rows)
            .child(scrollbar(handle, rgba_of(t.text, 0.28)))
            // The window's height, for the room of the lists.
            .child(
                canvas(
                    move |_, window, _| {
                        let now = f32::from(window.viewport_size().height);
                        if high.replace(now) != now {
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0(),
            );
        // The open submenu: beside its item, in line with the item's top
        // edge. The main menu hangs from the window's right edge, so its
        // submenus open to the left. Each goes to the other side with no room.
        let beside = open
            .path
            .get(depth)
            .and_then(|n| open.rows.borrow().get(&(prefix, *n)).copied())
            .filter(|_| depth < open.path.len())
            .map(|mut row| {
                row.origin.y -= px(PAD + 1.);
                deferred(
                    Positioner::side(row)
                        .placement(if open.list {
                            Placement::Left
                        } else {
                            Placement::Right
                        })
                        .align(Align::Start)
                        .margin(px(EDGE))
                        .child(self.bar_list(open, depth + 1, cx)),
                )
                .with_priority(4 + depth)
            });
        div().child(panel).children(beside).into_any_element()
    }

    /// The menu bar: File, Edit, View and Help over the top bar.
    pub fn menu_bar(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let open = self.bar.as_ref().filter(|o| !o.list);
        let at = open.and_then(|o| o.path.first().copied());
        Self::menu_surface(div().id("menu-bar"), Role::MenuBar, None, at)
            .h(px(BAR_H))
            .flex_none()
            .flex()
            .items_center()
            .bg(self.panel(t.frame))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(13.))
            .text_color(rgb(t.text_2))
            // A press on the bar beside the names closes the open menu.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.bar.is_some() {
                        this.bar_close(window, cx);
                        cx.notify();
                    }
                }),
            )
            .children(
                [
                    "section.file",
                    "section.edit",
                    "section.view",
                    "section.help",
                ]
                .map(tr)
                .into_iter()
                .enumerate()
                .map(|(n, name)| {
                    let lit = at == Some(n);
                    let button = Self::menu_activation(
                        Self::menu_item_button(("bar-menu", n), name, false),
                        false,
                        cx,
                        move |this, keys, window, cx| this.bar_toggle(Some(n), keys, window, cx),
                    );
                    let name = button
                        .aria_expanded(lit)
                        .h_full()
                        // GTK's menu bar: 8px at each side of a name, from the window's edge.
                        .px(px(8.))
                        .hover(|s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                        .when(lit, |d| d.bg(t.btn_fill()).text_color(rgb(t.text)))
                        .child(name)
                        // A press opens the menu. A press on the open menu's name closes it.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.bar_toggle(Some(n), false, window, cx);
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
                                o.rest = None;
                                cx.notify();
                            }
                        }));
                    // The menu hangs under the bar's rule, from the name's left edge.
                    Popup::new(("bar-menu-at", n), name)
                        .h_full()
                        .offset(px(1.))
                        .when_some(open.filter(|_| lit), |d, o| {
                            d.content(self.bar_list(o, 1, cx))
                        })
                }),
            )
            .into_any_element()
    }

    /// The header bar's menu button, in the top bar: the main menu, with
    /// File, Edit, View and Help as its submenus.
    pub fn menu_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let open = self.bar.as_ref().filter(|o| o.list);
        // The same quiet icon button as the gear beside it.
        let button = self
            .tip(
                self.icon_btn("open-menu", "menu", i18n::tr("gpui.mainMenu"), 14., (28., 28.))
                    .w(px(40.))
                    .h_full(),
                i18n::tr("gpui.mainMenu"),
            )
            .aria_expanded(open.is_some());
        let button = Self::menu_activation(button, false, cx, |this, keys, window, cx| {
            this.bar_toggle(None, keys, window, cx);
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.bar_toggle(None, false, window, cx);
            }),
        );
        // The main menu hangs under the button, from the button's right edge.
        div().id("open-menu-at").h_full().flex_none().child(
            Popup::new("open-menu-list", button)
                .h_full()
                .anchor(Anchor::TopRight)
                .when_some(open, |d, o| d.content(self.bar_list(o, 0, cx))),
        )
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
                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                    this.bar_close(window, cx);
                    cx.notify();
                }))
                .when(open.list && !held, |d| {
                    // No button shows: the main menu hangs from the window's top right corner.
                    d.child(
                        div()
                            .absolute()
                            .top(px(self.title_h() + 8.))
                            .right(px(8.))
                            .child(
                                Popup::new("bar-main-at", div())
                                    .anchor(Anchor::TopRight)
                                    .content(self.bar_list(open, 0, cx)),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    /// A menu that lost its bar closes: the layout went to the header bar.
    pub fn bar_settle(&mut self) {
        if self.bar.as_ref().is_some_and(|o| !o.list) && self.menu_now != "menu-bar" {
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
        if self.menu_sent.is_empty() {
            bind_accelerators(&menus, cx);
        }
        // macOS puts About, Settings and Quit under the app's name.
        let mut app = Vec::new();
        // `APP_MENU` of commands.ts: the commands, with their Mac names.
        for (id, mac) in [
            ("cmd.about", tr("cmd.about")),
            ("cmd.settings", tr("cmd.settingsMac")),
            ("cmd.quit", tr("cmd.quitMac")),
        ] {
            for (_, items) in &mut menus {
                if let Some(at) = items
                    .iter()
                    .position(|n| matches!(n, Node::Item(i) if i.id == id))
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
            let hide = i18n::arg("gpui.hideSkiff", "app", i18n::app_name());
            items.push(leaf(&hide, Run::Hide, true));
            items.push(leaf(i18n::tr("gpui.hideOthers"), Run::HideOthers, true));
            items.push(leaf(i18n::tr("gpui.showAll"), Run::ShowAll, true));
            items.push(Node::Sep);
            items.extend(quit);
            menus.insert(0, (i18n::app_name(), items));
        }
        let mut runs = HashMap::new();
        let mut sent = String::new();
        let menus: Vec<gpui::Menu> = menus
            .iter()
            .map(|(title, items)| system_menu(title, "", false, items, &mut runs, &mut sent))
            .collect();
        self.menu_runs = runs;
        if sent != self.menu_sent {
            self.menu_sent = sent;
            cx.defer(move |cx| cx.set_menus(menus));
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

/// AppKit looks up the key equivalent by action. A stable name keeps the
/// binding when recent workspaces or closed projects change the menu order.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(no_json)]
struct MenuCommand(String);

fn command_id(i: &MenuItem) -> &str {
    match i.id {
        "cmd.closeSplit" => "cmd.removeFromGroup",
        "" => &i.label,
        id => id,
    }
}

fn bind_accelerators(menus: &[(&str, Vec<Node>)], cx: &mut Context<Workspace>) {
    // GPUI's macOS menu reads these bindings even outside the context.
    // Leave window key dispatch to the existing keymap and modal handlers.
    let context = Rc::new(gpui::KeyBindingContextPredicate::Identifier(
        "SystemMenu".into(),
    ));
    let mut bindings = Vec::new();
    for (_, items) in menus {
        for node in items {
            let Node::Item(i) = node else { continue };
            if i.key.is_empty() || i.id == "cmd.sessionTheme" {
                continue;
            }
            let Some(key) = i.token.and_then(crate::keys::accelerator) else {
                continue;
            };
            if let Ok(binding) = gpui::KeyBinding::load(
                &key,
                Box::new(MenuCommand(command_id(i).into())),
                Some(context.clone()),
                false,
                None,
                cx,
            ) {
                bindings.push(binding);
            }
        }
    }
    cx.bind_keys(bindings);
}

fn system_menu(
    title: &str,
    parent: &str,
    off: bool,
    items: &[Node],
    runs: &mut HashMap<String, Run>,
    sent: &mut String,
) -> gpui::Menu {
    sent.push_str(&format!("[{title:?}:{off}"));
    let mut out = Vec::new();
    for (index, node) in items.iter().enumerate() {
        let i = match node {
            Node::Sep => {
                sent.push('|');
                out.push(gpui::MenuItem::Separator);
                continue;
            }
            Node::Item(i) => i,
        };
        let id = if parent.is_empty() {
            command_id(i).to_owned()
        } else {
            format!("{parent}/{index}/{:?}", i.label)
        };
        let disabled = off || !i.on;
        if let Some(children) = &i.sub {
            out.push(gpui::MenuItem::Submenu(system_menu(
                &i.label, &id, disabled, children, runs, sent,
            )));
            continue;
        }
        sent.push_str(&format!("{id:?}:{:?}:{disabled};", i.label));
        if !disabled {
            runs.insert(id.clone(), i.run.clone());
        }
        out.push(gpui::MenuItem::Action {
            name: i.label.clone().into(),
            action: Box::new(MenuCommand(id)),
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

pub fn system_handlers<E: InteractiveElement>(el: E, cx: &Context<Workspace>) -> E {
    if !cfg!(target_os = "macos") {
        return el;
    }
    el.on_action(cx.listener(|this, command: &MenuCommand, window, cx| {
        if let Some(run) = this.menu_runs.get(&command.0).cloned() {
            this.bar_run(run, window, cx);
        }
    }))
}

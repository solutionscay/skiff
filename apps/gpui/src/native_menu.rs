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
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use gpui::{
    Action, Anchor, AnyElement, Bounds, Context, Div, FontWeight, InteractiveElement, IntoElement,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Subscription, Task,
    Window,
    base::{Align, Placement, Popup, Positioner, Scrollbar},
    canvas, deferred, div,
    prelude::FluentBuilder,
    px, rgb, svg,
};

use crate::{
    Workspace, icons,
    tree::rgba_of,
    ui::{Act, Cmd, Entry, key_label},
};

/// The height of the menu bar.
pub const BAR_H: f32 = 28.;
/// The height of an item, and of the space above and under a list's items.
const ROW: f32 = 28.;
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
    /// The key that picks the item while the menu is open: "t" for Ctrl+Shift+T.
    hint: Option<&'static str>,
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
    /// The modifiers of the last key down. The window's own record of the
    /// held modifiers stays empty on some X11 servers.
    mods: Rc<Cell<Modifiers>>,
    /// Reads the modifiers of each key down while the menu is open.
    watch: Rc<RefCell<Option<Subscription>>>,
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
        .find(|i| i.sub.is_none() && i.hint == Some(key))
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
                Node::Item(i) if i.on && i.sub.is_none() && i.hint == Some(key) => {
                    Some(i.run.clone())
                }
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
        hint: None,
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
        hint: None,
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
                    Some(vec![leaf("No closed projects", Run::Act(Act::Absent), false)])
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
                                    leaf("Open", Run::Act(open), true),
                                    leaf("Remove…", Run::Act(remove), true),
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
                key: key.map(key_label).unwrap_or_default(),
                hint: key,
                on,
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
            scroll: Default::default(),
            rows: Rc::default(),
            high: Rc::new(Cell::new(f32::MAX)),
            pointer: None,
            rest: None,
            reveal: Cell::new(first),
            mods: Rc::default(),
            watch: Rc::default(),
        };
        match menu {
            Some(n) => open.path.push(n.min(3)),
            None if !list => open.path.push(0),
            None => {}
        }
        if first {
            open.first();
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
        // The keys have the menu now: a pointer that rests changes nothing.
        open.rest = None;
        open.reveal.set(true);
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
                    self.bar = None;
                }
            }
            "f10" => self.bar = None,
            // A key that an item shows picks that item.
            _ => {
                // Shift changes the character of a key and can leave the Shift
                // flag off: the keymap names the key itself.
                let (key, shifted) = match key {
                    "<" => (",", true),
                    ">" => (".", true),
                    "+" => ("=", true),
                    "_" => ("-", true),
                    ")" => ("0", true),
                    k => (k, false),
                };
                let m = open.mods.get();
                let app = if cfg!(target_os = "macos") {
                    m.platform
                } else {
                    m.control && (m.shift || shifted)
                };
                let held = if key.starts_with('f') && key.len() > 1 {
                    !m.control && !m.shift && !m.alt && !m.platform
                } else {
                    app && !m.alt
                };
                if held && let Some(run) = open.hint(key) {
                    self.bar_run(run, window, cx);
                }
            }
        }
    }

    /// Runs a menu item. The menu closes first, so the action finds the keys
    /// and the current row as they were.
    pub fn bar_run(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        self.bar = None;
        match run {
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

    /// One list of the open menu, with its open submenu beside its item.
    fn bar_list(&self, open: &Open, depth: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let pc = self.project_color(None);
        // The item the pointer waits on is lit in place of the open submenu's item.
        let hot = open
            .rest
            .as_ref()
            .filter(|r| r.0 == depth)
            .map(|r| r.1);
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
            let run = (i.on && !has_sub).then(|| i.run.clone());
            let shows = open.path.get(depth) == Some(&n) && has_sub;
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("bar-item-{depth}-{n}")))
                    .relative()
                    .h(px(ROW))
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
                            if let Some(run) = run.clone() {
                                this.bar_run(run, window, cx);
                            }
                        }),
                    ),
            );
        }
        let thumb = rgba_of(t.text, 0.28);
        let high = open.high.clone();
        let panel = div()
            .id(("bar-list", depth))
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
            .child(Scrollbar::vertical(handle).styles(move |s| {
                s.track(|s| s.bg(gpui::transparent_black()))
                    .thumb(|s| s.bg(thumb).width(px(6.)).radius(px(3.)))
                    .thumb_hover(|s| s.bg(thumb).width(px(6.)).radius(px(3.)))
                    .thumb_active(|s| s.bg(thumb).width(px(6.)).radius(px(3.)))
            }))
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
                        let name = div()
                            .id(("bar-menu", n))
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
                                    o.rest = None;
                                    cx.notify();
                                }
                            }));
                        // The menu hangs under its name, from the name's left edge.
                        Popup::new(("bar-menu-at", n), name)
                            .h_full()
                            .offset(px(-1.))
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
        let t = self.tokens;
        let open = self.bar.as_ref().filter(|o| o.list);
        let button = crate::ui::bar_button("open-menu", "menu", t.text_3, t.btn_fill())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if this.bar.take().is_none() && this.bar_free() {
                        this.bar_open(None, false);
                    }
                    cx.notify();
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
        let (mods, watch) = (open.mods.clone(), open.watch.clone());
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
                // The menu reads each key down before the window's handler gives it the key.
                .child(
                    canvas(
                        move |_, _, cx| {
                            if watch.borrow().is_none() {
                                let seen = cx.intercept_keystrokes(move |e, _, _| {
                                    mods.set(e.keystroke.modifiers);
                                });
                                *watch.borrow_mut() = Some(seen);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_0(),
                )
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
        // `APP_MENU` of commands.ts: the commands, with their Mac names.
        for (id, mac) in [
            ("cmd.about", "About Skiff"),
            ("cmd.settings", "Settings…"),
            ("cmd.quit", "Quit Skiff"),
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
            items.push(leaf("Hide Skiff", Run::Hide, true));
            items.push(leaf("Hide Others", Run::HideOthers, true));
            items.push(leaf("Show All", Run::ShowAll, true));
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

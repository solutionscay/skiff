//! The keyboard stops of Settings, as `appearance/settingsFocus.ts` moves
//! through them: the page list's tabs, then each control of the shown page.
//! Tab goes to the next stop. On a tab, Up and Down change the page and Right
//! goes into it. In a page, the arrows go to the nearest control, and Left
//! from the start of a row goes back to the tab. Enter and Space press.
//!
//! Each tab and each control has a focus handle of its own, and the window's
//! focus is on the one with the keys: a Kit Button or Switch tracks its
//! handle, and the Kit presses it on Enter and Space. `at` names the stop,
//! for a control that is not drawn yet, and `stops_sync` keeps the two in step.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, ScrollHandle, Styled, Window, canvas, div, point,
    prelude::FluentBuilder, px, rgb,
};

use super::Tab;
use crate::Workspace;

/// What a press of a control runs.
pub type Run = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Where the keys are in Settings.
#[derive(Clone, PartialEq, Debug)]
pub enum At {
    /// On a tab of the page list.
    Tab(Tab),
    /// On a control of the page.
    Stop(String),
    /// On the first control of the page whose name starts with these
    /// letters, when it is drawn. With none, on the page's first control.
    First(&'static str),
}

/// What a stop does with the keys.
pub enum Kind {
    /// A button, a switch or a picker: the Kit presses it on Enter and Space.
    Press,
    /// A text field: it takes the keys.
    Field,
    /// A part with keys of its own, such as the current row of a tree.
    /// The page has each key first.
    Own,
    /// The Esc key cap: only Tab stops on it.
    Quiet,
}

struct Stop {
    id: String,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    kind: Kind,
}

pub struct Stops {
    at: RefCell<At>,
    /// The stops of the last frame, in the order they were made.
    drawn: RefCell<Vec<Stop>>,
    /// The focus handle of each tab and control, by name.
    handles: RefCell<HashMap<String, FocusHandle>>,
    /// The stop that had the window's focus at the last sync.
    real: RefCell<Option<At>>,
    /// A press came to Settings since the last sync: the focus moved by it, not by Tab.
    pub pressed: Cell<bool>,
    /// The handle of Settings itself: Tab stays among its stops.
    trap: RefCell<Option<FocusHandle>>,
    /// The scroll of the page and of the page list.
    pub main: ScrollHandle,
    pub nav: ScrollHandle,
    /// The scroll of each list inside a page, by name.
    lists: RefCell<HashMap<String, ScrollHandle>>,
}

impl Stops {
    pub fn new(at: At) -> Self {
        Self {
            at: RefCell::new(at),
            drawn: RefCell::default(),
            handles: RefCell::default(),
            real: RefCell::new(None),
            pressed: Cell::new(false),
            trap: RefCell::new(None),
            main: ScrollHandle::new(),
            nav: ScrollHandle::new(),
            lists: RefCell::default(),
        }
    }

    pub fn at(&self) -> At {
        self.at.borrow().clone()
    }

    pub fn put(&self, at: At) {
        *self.at.borrow_mut() = at;
    }

    /// The handle of Settings itself, for the Kit's focus trap.
    pub fn trap(&self, cx: &App) -> FocusHandle {
        self.trap
            .borrow_mut()
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// The page scrolls so the control at `bounds` shows.
    fn reveal(&self, bounds: Bounds<Pixels>) {
        show(&self.main, bounds);
    }

    /// The list `name` inside a page scrolls so the control `id` shows.
    pub fn reveal_in(&self, name: &str, id: &str) {
        if let Some(bounds) = self.place(id) {
            show(&self.list(name), bounds);
        }
    }

    /// Where the control `id` of the last frame is.
    pub(super) fn place(&self, id: &str) -> Option<Bounds<Pixels>> {
        let drawn = self.drawn.borrow();
        drawn.iter().find(|s| s.id == id).map(|s| s.bounds.get())
    }

    /// The scroll of the list `name` inside a page.
    pub fn list(&self, name: &str) -> ScrollHandle {
        self.lists
            .borrow_mut()
            .entry(name.to_owned())
            .or_default()
            .clone()
    }

    /// The focus handle of the tab or control `name`. It lives as long as Settings is open.
    fn handle(&self, name: &str, cx: &App) -> FocusHandle {
        self.handles
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// The handle of a stop that has one.
    fn handle_of(&self, at: &At) -> Option<FocusHandle> {
        let handles = self.handles.borrow();
        match at {
            At::Tab(tab) => handles.get(&tab_name(*tab)).cloned(),
            At::Stop(id) => handles.get(id).cloned(),
            At::First(_) => None,
        }
    }

    /// The tab or control with the window's focus.
    fn focused(&self, window: &Window) -> Option<At> {
        let handles = self.handles.borrow();
        let (name, _) = handles.iter().find(|(_, h)| h.is_focused(window))?;
        let tab = super::HOST_TABS
            .into_iter()
            .chain(super::APP_TABS)
            .find(|t| tab_name(*t) == *name);
        Some(tab.map_or_else(|| At::Stop(name.clone()), At::Tab))
    }
}

/// `list` scrolls so what is at `bounds` shows.
pub(super) fn show(list: &ScrollHandle, bounds: Bounds<Pixels>) {
    let view = list.bounds();
    let (top, bottom) = (f32::from(view.origin.y), f32::from(view.bottom()));
    let (a, z) = (f32::from(bounds.origin.y), f32::from(bounds.bottom()));
    let offset = list.offset();
    if a < top {
        list.set_offset(point(offset.x, offset.y + px(top - a)));
    } else if z > bottom {
        list.set_offset(point(offset.x, offset.y - px(z - bottom)));
    }
}

/// The name of a tab's focus handle. No control has a name that starts so.
fn tab_name(tab: Tab) -> String {
    format!("\u{1}tab:{}", tab.name())
}

/// The line of a control: the middle of its height.
fn line(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.y) + f32::from(b.size.height) / 2.
}

/// Two controls on one line.
fn same_line(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    (line(a) - line(b)).abs() <= 6.
}

impl Workspace {
    fn stops(&self) -> Option<&Stops> {
        self.settings.as_ref().map(|s| &s.stops)
    }

    /// A new frame of Settings: the stops are made again.
    pub fn stops_begin(&self) {
        let Some(stops) = self.stops() else { return };
        stops.drawn.borrow_mut().clear();
        // A field that took the keys by a press or by Tab is the stop.
        if let Some(key) = self.input_focus.as_ref().filter(|k| k.starts_with("set.")) {
            stops.put(At::Stop(key.clone()));
        }
    }

    /// The frame's stops are made: the keys on "the first control" get its
    /// name, and the keys of a control that went with the redraw go to the
    /// first one. The window's focus follows at the next frame.
    pub fn stops_end(&self, window: &Window, cx: &Context<Self>) {
        let Some(stops) = self.stops() else { return };
        let start = match stops.at() {
            At::First(start) => start,
            At::Stop(id) if !stops.drawn.borrow().iter().any(|s| s.id == id) => "",
            _ => return,
        };
        let first = {
            let drawn = stops.drawn.borrow();
            let open = |s: &&Stop| !matches!(s.kind, Kind::Quiet);
            drawn
                .iter()
                .filter(open)
                .find(|s| s.id.starts_with(start))
                .or_else(|| drawn.iter().find(open))
                .map(|s| s.id.clone())
        };
        match first {
            Some(id) => stops.put(At::Stop(id)),
            None if matches!(stops.at(), At::First(_)) => return,
            None => stops.put(At::First("")),
        }
        // The control has its place after this frame: the page shows it then.
        let view = cx.entity();
        window.on_next_frame(move |window, cx| {
            view.update(cx, |this, _| {
                if let Some(stops) = this.stops()
                    && let At::Stop(id) = stops.at()
                    && let Some(bounds) = stops.place(&id)
                {
                    stops.reveal(bounds);
                }
            });
            window.refresh();
        });
    }

    /// Before a frame of Settings, when no field and nothing over Settings
    /// has the keys: a press or the Kit moved the window's focus to a tab or
    /// a control, and it has the keys; else the window's focus goes to the
    /// stop with the keys.
    pub fn stops_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stops) = self.stops() else { return };
        let real = stops.focused(window);
        let pressed = stops.pressed.replace(false);
        let mut tabbed = false;
        if let Some(to) = &real
            && real != *stops.real.borrow()
        {
            stops.put(to.clone());
            // The Kit's Tab moved the focus: the ring shows, and so does the control.
            if !pressed {
                tabbed = true;
                if let At::Stop(id) = to
                    && let Some(bounds) = stops.place(id)
                {
                    stops.reveal(bounds);
                }
            }
        }
        let at = stops.at();
        let want = match &at {
            At::Tab(tab) => Some(stops.handle(&tab_name(*tab), cx)),
            other => stops.handle_of(other),
        };
        let root = self.focus.clone();
        let to = want.unwrap_or(root);
        *stops.real.borrow_mut() = Some(at);
        if !to.is_focused(window) {
            window.focus(&to, cx);
        }
        if tabbed {
            self.kbd = true;
        }
    }

    /// The Kit's Tab, not a press, moved the focus to a field of Settings.
    pub fn stops_tabbed(&self) -> bool {
        self.stops().is_some_and(|s| !s.pressed.replace(false))
    }

    /// The handle of Settings itself, for the Kit's focus trap.
    pub fn stops_trap(&self, cx: &App) -> Option<FocusHandle> {
        self.stops().map(|s| s.trap(cx))
    }

    /// A tab or a control of Settings has the window's focus.
    pub fn stops_focused(&self, window: &Window) -> bool {
        self.stops().is_some_and(|s| s.focused(window).is_some())
    }

    /// The focus handle of a tab of the page list.
    pub fn tab_handle(&self, tab: Tab, cx: &App) -> Option<FocusHandle> {
        self.stops().map(|s| s.handle(&tab_name(tab), cx))
    }

    /// The tab or control has the keys, and the keyboard is in use: it shows the ring.
    pub fn stop_ringed(&self, at: &At) -> bool {
        self.kbd
            && self.input_focus.is_none()
            && self.ctx.is_none()
            && self.confirm.is_none()
            && self.avatar.is_none()
            && self.stops().is_some_and(|s| *s.at.borrow() == *at)
    }

    /// Makes `id` a stop of the page, and gives its focus handle. A Kit
    /// control tracks the handle. The control adds the mark as a child: it
    /// reads where the control is, and it is the ring, `inset` px inside the
    /// control with a `radius` px corner. The mark of a field or of a part
    /// with its own keys tracks the handle itself: the window's focus is on
    /// it while the stop has the keys and no text is in edit.
    pub fn stop_made(
        &self,
        id: &str,
        kind: Kind,
        inset: f32,
        radius: f32,
        cx: &App,
    ) -> (AnyElement, Option<FocusHandle>) {
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let handle = self.stops().map(|stops| stops.handle(id, cx));
        let own = match kind {
            // The Kit's input is the tab stop of a field.
            Kind::Field => handle.clone().map(|h| h.tab_stop(false)),
            Kind::Own => handle.clone().map(|h| h.tab_stop(true)),
            Kind::Press | Kind::Quiet => None,
        };
        if let Some(stops) = self.stops() {
            stops.drawn.borrow_mut().push(Stop {
                id: id.to_owned(),
                bounds: bounds.clone(),
                kind,
            });
        }
        let ring = self.stop_ringed(&At::Stop(id.to_owned()));
        let line = self.tokens.text_3;
        let mark = div()
            .absolute()
            .inset_0()
            .when_some(own, |d, h| d.track_focus(&h))
            .child(
                canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .when(ring, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset(px(inset))
                        .rounded(px(radius))
                        .border_1()
                        .border_color(rgb(line)),
                )
            })
            .into_any_element();
        (mark, handle)
    }

    /// The mark of a field or of a part with its own keys. See `stop_made`.
    pub fn stop(&self, id: &str, kind: Kind, inset: f32, radius: f32, cx: &App) -> AnyElement {
        self.stop_made(id, kind, inset, radius, cx).0
    }

    /// A press on a control: the keys are on it.
    pub fn stop_take(&mut self, id: &str) {
        if let Some(stops) = self.stops() {
            stops.put(At::Stop(id.to_owned()));
        }
    }

    /// `cx.listener`, as what a stop runs.
    pub fn press(
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Run {
        Rc::new(cx.listener(f))
    }

    /// The keys go to the page's tab, and the page list shows it.
    pub fn stops_to_tab(&self) {
        if let Some(s) = &self.settings {
            s.stops.put(At::Tab(s.tab));
            s.stops.nav.scroll_to_item(super::nav_item(s.tab));
        }
    }

    /// Ctrl+Shift+Right in Settings, and Right on a tab: into the page, at its first control.
    pub fn stops_enter(&mut self) {
        let first = self.stops().and_then(|stops| {
            let drawn = stops.drawn.borrow();
            drawn.iter().position(|s| !matches!(s.kind, Kind::Quiet))
        });
        match first {
            Some(i) => self.stop_go(i, false),
            None => {
                if let Some(stops) = self.stops() {
                    stops.put(At::First(""));
                }
            }
        }
    }

    /// The keys go to the stop `i` of the last frame. A field starts its
    /// edit. `tabbed`: Tab came to it, and its text is selected.
    fn stop_go(&mut self, i: usize, tabbed: bool) {
        let Some(stops) = self.stops() else { return };
        let (id, bounds, field) = {
            let drawn = stops.drawn.borrow();
            let Some(s) = drawn.get(i) else { return };
            (s.id.clone(), s.bounds.get(), matches!(s.kind, Kind::Field))
        };
        stops.put(At::Stop(id.clone()));
        // The page scrolls so the control shows.
        stops.reveal(bounds);
        if field {
            self.input_tabbed = tabbed;
            self.input_focus = Some(id);
        }
    }

    /// The keys go to the control `id` of the last frame.
    pub fn stops_go_to(&mut self, id: &str) {
        let at = self
            .stops()
            .and_then(|stops| stops.drawn.borrow().iter().position(|s| s.id == id));
        if let Some(i) = at {
            self.stop_go(i, false);
        }
    }

    /// What a key does on the stop with the keys.
    fn stops_plan(&self, key: &str) -> Option<Do> {
        let stops = self.stops()?;
        let tabs: Vec<Tab> = super::HOST_TABS
            .into_iter()
            .chain(super::APP_TABS)
            .collect();
        let drawn = stops.drawn.borrow();
        // Each stop but the Esc key cap, for the arrows.
        let all: Vec<usize> = (0..drawn.len())
            .filter(|i| !matches!(drawn[*i].kind, Kind::Quiet))
            .collect();
        // Tab and Shift+Tab: each tab of the page list, then each control
        // of the page, and around.
        let tabbed = |n: Option<usize>| {
            let all = tabs.len() + drawn.len();
            let to = match (n, key) {
                (Some(n), "tab") => (n + 1) % all,
                (Some(n), _) => (n + all - 1) % all,
                (None, "tab") => 0,
                (None, _) => all - 1,
            };
            match tabs.get(to) {
                Some(tab) => Do::Tab(*tab),
                None => Do::Edit(to - tabs.len()),
            }
        };
        let id = match stops.at() {
            At::Tab(tab) => {
                return Some(match key {
                    "up" | "down" => Do::Step(key == "up"),
                    "right" => Do::Enter,
                    "tab" | "shift-tab" => tabbed(tabs.iter().position(|t| *t == tab)),
                    _ => return None,
                });
            }
            At::First(_) => {
                return Some(match key {
                    "right" | "down" => Do::Enter,
                    "left" | "up" => Do::Back,
                    "tab" | "shift-tab" => tabbed(None),
                    _ => return None,
                });
            }
            At::Stop(id) => id,
        };
        // The control went with a redraw: the keys go back to the tab.
        let Some(i) = drawn.iter().position(|s| s.id == id) else {
            return Some(Do::Back);
        };
        let place = |i: usize| drawn[i].bounds.get();
        let here = place(i);
        Some(match key {
            // The Kit presses a button, a switch or a picker.
            "enter" | "space" => match &drawn[i].kind {
                Kind::Field => Do::Go(i),
                _ => return None,
            },
            "tab" | "shift-tab" => tabbed(Some(tabs.len() + i)),
            "left" | "right" => {
                let n = all.iter().position(|x| *x == i);
                let to = match (n, key) {
                    (Some(n), "left") if n > 0 => Some(all[n - 1]),
                    (Some(n), "right") if n + 1 < all.len() => Some(all[n + 1]),
                    _ => None,
                }
                .filter(|to| same_line(place(*to), here));
                match to {
                    Some(to) => Do::Go(to),
                    // Left from the start of a row goes back to the tab.
                    None if key == "left" => Do::Back,
                    None => Do::Stay,
                }
            }
            "up" | "down" => {
                let dir = if key == "down" { 1. } else { -1. };
                let mut best: Option<(usize, f32, f32)> = None;
                for &c in &all {
                    let dy = (line(place(c)) - line(here)) * dir;
                    if dy <= 6. {
                        continue;
                    }
                    let dx = f32::from(place(c).origin.x - here.origin.x).abs();
                    let nearer = best.is_none_or(|(_, row, x)| {
                        dy < row - 6. || ((dy - row).abs() <= 6. && dx < x)
                    });
                    if nearer {
                        best = Some((c, dy, dx));
                    }
                }
                best.map_or(Do::Stay, |(to, _, _)| Do::Go(to))
            }
            _ => return None,
        })
    }

    /// An arrow from the stop with the keys goes to another control.
    pub fn stops_leads(&self, key: &str) -> bool {
        matches!(self.stops_plan(key), Some(Do::Go(_)))
    }

    /// A key in Settings that no field and no page took. True: a stop used it.
    pub fn stops_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(plan) = self.stops_plan(key) else {
            return false;
        };
        match plan {
            Do::Stay => {}
            Do::Step(up) => self.step_page(up, cx),
            Do::Enter => self.stops_enter(),
            Do::Back => self.stops_to_tab(),
            Do::Tab(tab) => {
                if let Some(stops) = self.stops() {
                    stops.put(At::Tab(tab));
                    stops.nav.scroll_to_item(super::nav_item(tab));
                }
            }
            Do::Go(i) => self.stop_go(i, false),
            Do::Edit(i) => self.stop_go(i, true),
        }
        cx.notify();
        true
    }
}

/// What a key does in Settings.
enum Do {
    Stay,
    /// The previous or the next page.
    Step(bool),
    /// Into the page.
    Enter,
    /// Back to the page's tab.
    Back,
    Tab(Tab),
    /// To a stop of the last frame. A field starts its edit.
    Go(usize),
    /// To a stop of the last frame, by Tab. A field has its text selected.
    Edit(usize),
}

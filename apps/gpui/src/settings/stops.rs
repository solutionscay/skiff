//! The keyboard stops of Settings, as `appearance/settingsFocus.ts` moves
//! through them: the page list's tabs, then each control of the shown page.
//! Tab goes to the next stop. On a tab, Up and Down change the page and Right
//! goes into it. In a page, the arrows go to the nearest control, and Left
//! from the start of a row goes back to the tab. Enter and Space press.
//!
//! The window's focus stays on the window or on a text field, so the stop
//! with the keys is a name here, as the tree's current row is.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{
    AnyElement, AnyWindowHandle, App, Bounds, ClickEvent, Context, IntoElement, KeyboardClickEvent,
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
    /// A button, a switch or a picker: Enter and Space press it.
    Press(Run),
    /// A text field: it takes the keys.
    Field,
    /// A part with keys of its own, such as the current row of a tree.
    /// The page has each key first.
    Own,
    /// The Esc key cap: only Tab stops on it.
    Quiet(Run),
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
    window: Cell<Option<AnyWindowHandle>>,
    /// The scroll of the page and of the page list.
    pub main: ScrollHandle,
    pub nav: ScrollHandle,
}

impl Stops {
    pub fn new(at: At) -> Self {
        Self {
            at: RefCell::new(at),
            drawn: RefCell::default(),
            window: Cell::new(None),
            main: ScrollHandle::new(),
            nav: ScrollHandle::new(),
        }
    }

    pub fn at(&self) -> At {
        self.at.borrow().clone()
    }

    pub fn put(&self, at: At) {
        *self.at.borrow_mut() = at;
    }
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
    pub fn stops_begin(&self, window: &Window) {
        let Some(stops) = self.stops() else { return };
        stops.drawn.borrow_mut().clear();
        stops.window.set(Some(window.window_handle()));
        // A field that took the keys by a press or by Tab is the stop.
        if let Some(key) = self.input_focus.as_ref().filter(|k| k.starts_with("set.")) {
            stops.put(At::Stop(key.clone()));
        }
    }

    /// The frame's stops are made: the keys on "the first control" get its name.
    pub fn stops_end(&self) {
        let Some(stops) = self.stops() else { return };
        let At::First(start) = stops.at() else {
            return;
        };
        let first = {
            let drawn = stops.drawn.borrow();
            let open = |s: &&Stop| !matches!(s.kind, Kind::Quiet(_));
            drawn
                .iter()
                .filter(open)
                .find(|s| s.id.starts_with(start))
                .or_else(|| drawn.iter().find(open))
                .map(|s| s.id.clone())
        };
        if let Some(id) = first {
            stops.put(At::Stop(id));
        }
    }

    /// The tab or control has the keys, and the keyboard is in use: it shows the ring.
    pub fn stop_ringed(&self, at: &At) -> bool {
        self.kbd
            && self.input_focus.is_none()
            && self.ctx.is_none()
            && self.confirm.is_none()
            && self.stops().is_some_and(|s| *s.at.borrow() == *at)
    }

    /// Makes `id` a stop of the page. The control adds the answer as a child:
    /// it reads where the control is, and it is the ring, `inset` px inside
    /// the control with a `radius` px corner.
    pub fn stop(&self, id: &str, kind: Kind, inset: f32, radius: f32) -> AnyElement {
        let bounds = Rc::new(Cell::new(Bounds::default()));
        if let Some(stops) = self.stops() {
            stops.drawn.borrow_mut().push(Stop {
                id: id.to_owned(),
                bounds: bounds.clone(),
                kind,
            });
        }
        let ring = self.stop_ringed(&At::Stop(id.to_owned()));
        let line = self.tokens.text_3;
        div()
            .absolute()
            .inset_0()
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
            .into_any_element()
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

    /// Enter or Space on a stop: its press, with the control's place for a menu.
    fn stop_press(&self, run: Run, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let Some(window) = self.stops().and_then(|s| s.window.get()) else {
            return;
        };
        let event = ClickEvent::Keyboard(KeyboardClickEvent {
            bounds,
            ..Default::default()
        });
        let view = cx.entity();
        // The press needs the window, which the key still holds.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| run(&event, window, cx));
            view.update(cx, |_, cx| cx.notify());
        });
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
            drawn.iter().position(|s| !matches!(s.kind, Kind::Quiet(_)))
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

    /// The keys go to the stop `i` of the last frame. `edit`: a field takes
    /// them, as Tab and Enter give them. An arrow stops on a field and does
    /// not start its edit: a field does not give the arrows back.
    fn stop_go(&mut self, i: usize, edit: bool) {
        let Some(stops) = self.stops() else { return };
        let (id, bounds, field) = {
            let drawn = stops.drawn.borrow();
            let Some(s) = drawn.get(i) else { return };
            (s.id.clone(), s.bounds.get(), matches!(s.kind, Kind::Field))
        };
        stops.put(At::Stop(id.clone()));
        // The page scrolls so the control shows.
        let view = stops.main.bounds();
        let (top, bottom) = (f32::from(view.origin.y), f32::from(view.bottom()));
        let (a, z) = (f32::from(bounds.origin.y), f32::from(bounds.bottom()));
        let offset = stops.main.offset();
        if a < top {
            stops
                .main
                .set_offset(point(offset.x, offset.y + px(top - a)));
        } else if z > bottom {
            stops
                .main
                .set_offset(point(offset.x, offset.y - px(z - bottom)));
        }
        if field && edit {
            self.input_tabbed = true;
            self.input_focus = Some(id);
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
            .filter(|i| !matches!(drawn[*i].kind, Kind::Quiet(_)))
            .collect();
        let id = match stops.at() {
            At::Tab(tab) => {
                return Some(match key {
                    "up" | "down" => Do::Step(key == "up"),
                    "right" => Do::Enter,
                    "enter" | "space" => Do::Show(tab),
                    // The next tab; after the last one, the page.
                    "tab" => {
                        let i = tabs.iter().position(|t| *t == tab).unwrap_or(0);
                        match tabs.get(i + 1) {
                            Some(next) => Do::Tab(*next),
                            None if drawn.is_empty() => Do::Tab(tabs[0]),
                            None => Do::Edit(0),
                        }
                    }
                    _ => return None,
                });
            }
            At::First(_) => {
                return Some(match key {
                    "tab" | "right" | "down" => Do::Enter,
                    "left" | "up" => Do::Back,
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
            "enter" | "space" => match &drawn[i].kind {
                Kind::Press(run) | Kind::Quiet(run) => Do::Press(run.clone(), here),
                Kind::Field => Do::Edit(i),
                Kind::Own => return None,
            },
            "tab" if i + 1 < drawn.len() => Do::Edit(i + 1),
            "tab" => Do::Tab(tabs[0]),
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
            Do::Show(tab) => {
                self.show_tab(tab, cx);
                self.stops_to_tab();
            }
            Do::Tab(tab) => {
                if let Some(stops) = self.stops() {
                    stops.put(At::Tab(tab));
                    stops.nav.scroll_to_item(super::nav_item(tab));
                }
            }
            Do::Go(i) => self.stop_go(i, false),
            Do::Edit(i) => self.stop_go(i, true),
            Do::Press(run, bounds) => self.stop_press(run, bounds, cx),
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
    Show(Tab),
    Tab(Tab),
    /// To a stop of the last frame.
    Go(usize),
    /// To a stop of the last frame. A field starts its edit.
    Edit(usize),
    Press(Run, Bounds<Pixels>),
}

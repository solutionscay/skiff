//! One local pin list across Hosts. Each Host keeps its full order, including hidden rows.
use gpui::{prelude::*, *};
use skiff_client::host::data;
use skiff_host_api::{Capability, SkipperEdit};
use std::{cell::Cell, rc::Rc, sync::Arc};

use super::AGENT_KEY;
use crate::{
    Keys, Workspace,
    hosts::Phase,
    i18n, store,
    ui::{Act, Entry, item},
};

pub type Pin = (Option<String>, Option<String>);
const PINS: &str = "skipper_pins";

fn read(text: Option<&str>) -> Vec<Pin> {
    let mut pins = Vec::new();
    if let Some(Ok(rows)) = text.map(serde_json::from_str::<Vec<serde_json::Value>>) {
        for row in rows {
            if let Ok(pin) = serde_json::from_value::<Pin>(row)
                && !pins.contains(&pin)
            {
                pins.push(pin);
            }
        }
    }
    pins
}

fn edit(change: impl FnOnce(&mut Vec<Pin>)) -> anyhow::Result<Vec<Pin>> {
    let mut pins = Vec::new();
    store::update(PINS, |old| {
        pins = read(old);
        change(&mut pins);
        Ok(Some(serde_json::to_string(&pins)?))
    })?;
    Ok(pins)
}

#[derive(Default)]
pub struct List {
    pub pins: Vec<Pin>,
    changed: Arc<std::sync::atomic::AtomicBool>,
    pub scroll: ScrollHandle,
    pub numbers: bool,
    pub navigation: Vec<usize>,
    rows: std::cell::RefCell<Vec<Row>>,
    pub(super) pressed_current: Option<Pin>,
    tail: Rc<Cell<Option<(u64, Pixels)>>>,
    press: Option<Press>,
    pub groups: super::groups::Groups,
    writing: std::collections::HashSet<u64>,
}

impl List {
    pub fn load() -> Self {
        Self {
            pins: read(store::get(PINS).as_deref()),
            groups: super::groups::Groups::load(),
            ..Self::default()
        }
    }

    pub(crate) fn current_pin(&self) -> Option<Pin> {
        self.rows.borrow().iter().find(|r| r.current).map(|r| r.pin.clone())
    }

    /// Count a shortcut and its member once in a selection range.
    pub(super) fn row_order(&self) -> Vec<Pin> {
        self.rows
            .borrow()
            .iter()
            .filter(|r| r.pinned || !self.pins.contains(&r.pin))
            .map(|r| r.pin.clone())
            .collect()
    }

    pub fn pinned(&self, host: &Option<String>, scope: Option<&str>) -> bool {
        self.pins.iter().any(|(h, s)| h == host && s.as_deref() == scope)
    }
}

pub fn row_key(pin: &Pin, session: Option<&str>) -> String {
    match session {
        Some(id) => format!("session:{id}"),
        None if pin.1.is_none() => AGENT_KEY.into(),
        None => format!("pin:{pin:?}"),
    }
}

impl Workspace {
    fn edit_pins(&mut self, change: impl FnOnce(&mut Vec<Pin>)) {
        match edit(change) {
            Ok(pins) => self.hosts.skippers.pins = pins,
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn prune_pins(&mut self) {
        let known = |p: &Pin| p.0.as_deref().is_none_or(|id| self.hosts.find(id).is_some());
        if self.hosts.skippers.pins.iter().any(|p| !known(p)) {
            let ids: Vec<_> = self.hosts.known.iter().map(|h| h.id.clone()).collect();
            self.edit_pins(|pins| pins.retain(|p| p.0.as_ref().is_none_or(|id| ids.contains(id))));
        }
    }

    pub fn rename_pin(&mut self, from: &str, to: &str) {
        let key = |f: &str| (self.hosts.shown.clone(), Some(format!("fleet:{f}")));
        let (old, new) = (key(from), key(to));
        if old != new && self.hosts.skippers.pins.contains(&old) {
            self.edit_pins(|pins| {
                if pins.contains(&old) {
                    pins.retain(|p| p != &new);
                    if let Some(p) = pins.iter_mut().find(|p| **p == old) {
                        *p = new;
                    }
                }
            });
        }
    }

    pub fn set_pin(&mut self, pin: Pin, on: bool) {
        self.edit_pins(|pins| {
            if !on {
                pins.retain(|p| *p != pin);
            } else if !pins.contains(&pin) {
                pins.push(pin);
            }
        });
    }

    pub(super) fn pin_session(&self, pin: &Pin) -> Option<usize> {
        if pin.0 != self.hosts.shown {
            return None;
        }
        match &pin.1 {
            Some(scope) => self.skipper_of(scope),
            None => self.admiral(),
        }
    }

    fn skipper_menu(&mut self, pin: Pin, at: Point<Pixels>) {
        if self.skipper_selection_menu(&pin, at) {
            return;
        }
        let on = !self.hosts.skippers.pins.contains(&pin);
        let label = i18n::tr(if on { "skippers.pin" } else { "skippers.unpin" });
        let action = Entry::Item(item("view-pin", label, None, Act::Pin(pin.clone(), on)));
        let up = self.host_route(&pin.0).is_some_and(|r| self.focus_route(r));
        if up && let Some(i) = self.pin_session(&pin) {
            let id = self.screens[i].info.id.clone();
            self.row_menu(&id, at);
        } else if up && pin.1.is_none() {
            self.admiral_menu(None, at);
        } else {
            let name = pin.1.as_deref().unwrap_or("Admiral").trim_start_matches("fleet:");
            let mut entries = vec![action];
            entries.extend(self.skipper_group_entry(&pin));
            return self.open_ctx(name.into(), entries, at, self.project_color(None));
        }
        let leave = self.skipper_group_entry(&pin);
        if let Some(menu) = &mut self.ctx {
            menu.entries.insert(0, action);
            if let Some(leave) = leave {
                menu.entries.insert(1, leave);
            }
            menu.lit = 0;
        }
    }

    /// A selected group member can have no session and no pin of its own.
    pub(crate) fn skipper_without_session(&self, key: &str) -> Option<Pin> {
        key.strip_prefix("pin:")?;
        let list = &self.hosts.skippers;
        let members = list.groups.list.iter()
            .filter(|g| g.host == self.hosts.shown)
            .flat_map(|g| g.members.iter().map(|(scope, _)| (g.host.clone(), scope.clone())));
        list.pins.iter().cloned().chain(members).find(|pin| {
            pin.0 == self.hosts.shown
                && row_key(pin, None) == key
                && pin.1.as_deref().is_some_and(|s| self.skipper_of(s).is_none())
        })
    }

    pub fn skipper_menu_key(&mut self, key: &str, at: Point<Pixels>) -> bool {
        let scope = if let Some(i) = key.strip_prefix("session:").and_then(|id| self.find(id)) {
            let s = &self.screens[i].info;
            if !s.coordinator && Self::skipper_scope(s).is_none() {
                return false;
            }
            Self::skipper_scope(s).map(str::to_owned)
        } else if key == AGENT_KEY {
            None
        } else if let Some(pin) = self.skipper_without_session(key) {
            pin.1
        } else {
            return false;
        };
        self.skipper_menu((self.hosts.shown.clone(), scope), at);
        true
    }

    pub fn open_skipper_row(&mut self, pin: &Pin, cx: &mut Context<Self>) {
        let Some(route) = self.host_route(&pin.0) else {
            if let Some(a) = self.hosts.attempts.get(&pin.0) {
                if a.phase == Phase::Failed {
                    self.host_retry(a.n, cx);
                }
            } else {
                self.host_pick(pin.0.clone(), cx);
            }
            return;
        };
        self.hosts.skippers.groups.clear_picks();
        let up = self.focus_route(route);
        if self.hosts.shown != pin.0 {
            return;
        }
        self.tree_selection = Default::default();
        self.keys = Keys::Tree;
        if let Some(i) = self.pin_session(pin) {
            let id = self.screens[i].info.id.clone();
            self.open_crew(Some(&id));
        } else if up {
            self.current = Some(row_key(pin, None));
            match &pin.1 {
                None => self.start_admiral(),
                Some(scope) if self.remote() => self.start_remote_pin(scope, cx),
                Some(scope) => self.start_skipper(scope, cx),
            }
        }
    }

    pub fn pin_status(&self, pin: &Pin) -> Option<&'static str> {
        if self.hosts.up(pin.0.as_deref()) {
            return None;
        }
        let connecting = self.host_route(&pin.0).is_none()
            && self
                .hosts
                .attempts
                .get(&pin.0)
                .is_some_and(|a| a.phase == Phase::Connecting);
        Some(i18n::tr(if connecting {
            "skippers.wordConnecting"
        } else {
            "skippers.wordOffline"
        }))
    }

    pub fn pinned_section(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.hosts.skippers.rows.borrow_mut().clear();
        self.hosts.skippers.tail.set(None);
        self.hosts.skippers.groups.begin_draw();
        self.hosts.skippers.navigation.clear();
        if !self.skippers_view || self.hosts.skippers.pins.is_empty() {
            return None;
        }
        let mut rows = div()
            .id("pinned-rows")
            .track_scroll(&self.hosts.skippers.scroll)
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll();
        let mut number = 0;
        for (index, pin) in self.hosts.skippers.pins.clone().into_iter().enumerate() {
            number += usize::from(pin.1.is_some());
            let route = self.host_route(&pin.0);
            let mut draw = |view: &mut Workspace| {
                let i = view.pin_session(&pin);
                if let Some(r) = route
                    && !view.hosts.down
                {
                    let key = row_key(&pin, i.map(|i| view.screens[i].info.id.as_str()));
                    view.hosts.navigation.push((r, key));
                    view.hosts.skippers.navigation.push(index);
                }
                view.skipper_row(pin.clone(), i, true, number, cx)
            };
            let row = match route {
                Some(route) => self.with_host(route, draw)?,
                None => draw(self),
            };
            rows = rows.child(row);
        }
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .min_h_0()
                .max_h(relative(0.5))
                .child(
                    div()
                        .h(px(28.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(12.))
                        .text_color(rgb(self.tokens.text_3))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(i18n::tr("skippers.pinned")),
                )
                .child(rows)
                .into_any_element(),
        )
    }

    pub fn pick_skipper(&mut self, n: usize, cx: &mut Context<Self>) {
        let pins = &self.hosts.skippers.pins;
        let numbered = pins.iter().filter(|p| p.1.is_some());
        let count = numbered.clone().count();
        if let Some(pin) = numbered.cloned().nth(n - 1) {
            self.open_skipper_row(&pin, cx);
            if let Some(i) = self.hosts.skippers.pins.iter().position(|p| *p == pin) {
                self.hosts.skippers.scroll.scroll_to_item(i);
            }
        } else if let Some(scope) = self
            .skipper_scopes(false)
            .into_iter()
            .filter(|s| !self.hosts.skippers.pinned(&self.hosts.shown, Some(s)))
            .nth(n - count - 1)
        {
            self.open_skipper_row(&(self.hosts.shown.clone(), Some(scope)), cx);
            self.tree_selection.reveal.set(true);
        }
    }

    // Include hidden workspaces and scopes not yet in the inventory when saving.
    pub fn skipper_scopes(&self, all: bool) -> Vec<String> {
        let mut scopes = Vec::new();
        let mut add = |scope: &str| {
            if !scopes.iter().any(|s| s == scope) {
                scopes.push(scope.to_owned());
            }
        };
        for scope in &self.skippers_order {
            add(scope);
        }
        for (fleet, projects) in self.project_sections(all) {
            if let Some(f) = fleet {
                add(&format!("fleet:{f}"));
            }
            for i in projects {
                add(&self.projects[i].name);
            }
        }
        for s in &self.screens {
            if let Some(scope) = Self::skipper_scope(&s.info) {
                add(scope);
            }
        }
        if all {
            scopes.retain(|s| self.skippers_order.contains(s) || self.skipper_of(s).is_some());
        } else {
            let visible: std::collections::HashSet<_> = self.visible_skippers().map(|(_, s)| s).collect();
            scopes.retain(|s| visible.contains(s.as_str()));
        }
        scopes
    }
}

struct Row {
    pin: Pin,
    current: bool,
    pinned: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

enum Target {
    Shortcut(Pin, bool),
    Heading(String),
    Row(Pin, bool),
    Tail,
}

struct Press {
    source: Pin,
    pinned: bool,
    route: Option<u64>,
    name: String,
    start: Pixels,
    pointer: Option<Point<Pixels>>,
    mark: Option<Target>,
    cancelled: bool,
}

fn moved<T: PartialEq>(list: &mut Vec<T>, source: &T, anchor: &T, after: bool) -> bool {
    let Some(i) = list.iter().position(|p| p == source) else {
        return false;
    };
    let Some(j) = list.iter().position(|p| p == anchor) else {
        return false;
    };
    let at = j + usize::from(after);
    if at == i || at == i + 1 {
        return false;
    }
    let row = list.remove(i);
    list.insert(at - usize::from(at > i), row);
    true
}

impl Workspace {
    fn can_order(&self, route: u64) -> bool {
        self.hosts.generation == route
            && !self.hosts.down
            && !self.hosts.skippers.writing.contains(&route)
            && self.connection.matches_clipboard_route(self.remote())
            && (!self.remote()
                || self
                    .image_host()
                    .is_some_and(|c| c.hello().require(&Capability::skipper_config()).is_ok()))
    }

    fn arm_skipper(&mut self, pin: Pin, pinned: bool, name: String, y: Pixels) {
        self.clear_skipper_press();
        let route = self.host_route(&pin.0);
        if !pinned && !route.is_some_and(|r| self.can_order(r)) {
            return;
        }
        let list = &mut self.hosts.skippers;
        list.press = Some(Press {
            source: pin,
            pinned,
            route,
            name,
            start: y,
            pointer: None,
            mark: None,
            cancelled: false,
        });
    }

    pub(super) fn skipper_gesture(
        &self,
        row: Stateful<Div>,
        pin: &Pin,
        pinned: bool,
        current: bool,
        name: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let list = &self.hosts.skippers;
        let bounds = Rc::new(Cell::new(Bounds::default()));
        list.rows.borrow_mut().push(Row {
            pin: pin.clone(),
            current,
            pinned,
            bounds: bounds.clone(),
        });
        let menu = pin.clone();
        let source = pin.clone();
        let label = name.to_owned();
        let mut row = row
            .relative()
            .child(
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.cancel_skipper_drag();
                    this.skipper_menu(menu.clone(), e.position);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, _| {
                    // Host capture already switched focus. Read the row that was
                    // current in the pressed frame before mouse-up can redraw it.
                    let list = &mut this.hosts.skippers;
                    list.pressed_current = list.current_pin();
                    this.arm_skipper(source.clone(), pinned, label.clone(), e.position.y);
                }),
            );
        if let Some(p) = &list.press
            && p.pointer.is_some()
            && !p.cancelled
        {
            if p.pinned == pinned && p.source == *pin {
                row = row.opacity(0.4);
            }
            let edge = match &p.mark {
                Some(Target::Shortcut(target, after)) if pinned && target == pin => Some(*after),
                Some(Target::Row(target, after)) if !pinned && target == pin => Some(*after),
                _ => None,
            };
            if let Some(after) = edge {
                let line = div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(rgb(self.tokens.text));
                row = row.child(if after { line.bottom_0() } else { line.top_0() });
            }
        }
        row
    }

    pub(super) fn skipper_heading_target(&self, id: &str) -> bool {
        matches!(
            self.hosts.skippers.press.as_ref().and_then(|p| p.mark.as_ref()),
            Some(Target::Heading(target)) if target == id
        )
    }

    /// Measure the whole Host list. Its last item can be a folded heading,
    /// a member, or a loose row. A Host header never belongs to the tail.
    pub(crate) fn skipper_tail(&self, list: Div) -> Div {
        let skippers = &self.hosts.skippers;
        let tail = skippers.tail.clone();
        let route = self.hosts.generation;
        let marked = skippers.press.as_ref().is_some_and(|p| {
            p.route == Some(route) && matches!(p.mark, Some(Target::Tail))
        });
        list.relative()
            .child(
                canvas(move |b, _, _| tail.set(Some((route, b.bottom()))), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .when(marked, |d| {
                d.child(div().absolute().bottom_0().w_full().h(px(2.)).bg(rgb(self.tokens.text)))
            })
    }

    fn skipper_target(&self, pos: Point<Pixels>) -> Option<Target> {
        let list = &self.hosts.skippers;
        let p = list.press.as_ref()?;
        let rows = list.rows.borrow();
        if !rows.iter().any(|r| r.pinned == p.pinned && r.pin == p.source) {
            return None;
        }
        // Only a drag within Pinned changes the shortcut order, across Hosts too.
        if p.pinned && list.scroll.bounds().contains(&pos) {
            let row = rows.iter().find(|r| r.pinned && r.bounds.get().contains(&pos))?;
            return (row.pin != p.source)
                .then(|| Target::Shortcut(row.pin.clone(), pos.y >= row.bounds.get().center().y));
        }
        let host = &p.source.0;
        if !self.tree_scroll.bounds().contains(&pos)
            || self.host_route(host) != p.route
            || !self.hosts.up(host.as_deref())
            || (!p.pinned && !self.can_order(p.route?))
        {
            return None;
        }
        let can_leave = list.groups.of(&p.source).is_some();
        let can_reorder = !p.pinned && p.source.1.is_some();
        if let Some(g) = list.groups.head_at(pos) {
            return (g.host == *host).then(|| Target::Heading(g.id.clone()));
        }
        if let Some(row) = rows.iter().find(|r| !r.pinned && r.bounds.get().contains(&pos)) {
            if row.pin.0 != *host {
                return None;
            }
            let into = list.groups.of(&row.pin).is_some();
            if row.pin == p.source || (!into && !can_leave && !can_reorder) {
                return None;
            }
            let after = !into && row.pin.1.is_none() || pos.y >= row.bounds.get().center().y;
            return Some(Target::Row(row.pin.clone(), after));
        }
        let (last, bottom) = list.tail.get()?;
        (p.route == Some(last) && pos.y >= bottom && (can_leave || can_reorder))
            .then_some(Target::Tail)
    }

    pub fn move_skipper_pointer(&mut self, e: &MouseMoveEvent) -> bool {
        if self.move_group_head(e) {
            return true;
        }
        let Some(p) = &self.hosts.skippers.press else {
            return false;
        };
        if !e.dragging() {
            self.hosts.skippers.press = None;
            return true;
        }
        if p.cancelled || p.pointer.is_none() && (e.position.y - p.start).abs() < px(5.) {
            return false;
        }
        let target = self.skipper_target(e.position);
        if let Some(p) = &mut self.hosts.skippers.press {
            p.pointer = Some(e.position);
            p.mark = target;
        }
        true
    }

    pub fn clear_skipper_press(&mut self) -> bool {
        let head = self.clear_group_head();
        self.hosts.skippers.press.take().is_some() || head
    }

    pub fn cancel_skipper_drag(&mut self) -> bool {
        if self.cancel_group_head() {
            return true;
        }
        let Some(p) = &mut self.hosts.skippers.press else {
            return false;
        };
        p.cancelled = true;
        p.mark = None;
        true
    }

    pub fn skipper_ghost(&self) -> Option<Div> {
        let (pos, name) = match self.group_head_ghost() {
            Some(ghost) => ghost,
            None => {
                let p = self.hosts.skippers.press.as_ref()?;
                if p.cancelled {
                    return None;
                }
                (p.pointer?, p.name.clone())
            }
        };
        let t = self.tokens;
        Some(
            div()
                .absolute()
                .left(pos.x + px(12.))
                .top(pos.y - px(12.))
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(8.))
                .border_1()
                .border_color(rgb(t.rule_strong))
                .bg(rgb(t.bg_raised))
                .text_color(rgb(t.text))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .shadow_lg()
                .child(name),
        )
    }

    pub fn release_skipper(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if let Some(done) = self.release_group_head(pos) {
            return done;
        }
        if self.hosts.skippers.press.is_none() {
            return false;
        }
        let target = self.skipper_target(pos);
        let Some(p) = self.hosts.skippers.press.take() else {
            return false;
        };
        if p.cancelled || !self.skippers_view || self.ctx.is_some() {
            return true;
        }
        if p.pointer.is_none() {
            return false;
        }
        let outside = match target {
            None => return true,
            Some(Target::Shortcut(anchor, after)) => {
                self.edit_pins(|pins| {
                    moved(pins, &p.source, &anchor, after);
                });
                return true;
            }
            Some(Target::Heading(id)) => {
                self.skipper_group_move(&p.source, Some(&id), None);
                return true;
            }
            Some(Target::Row(anchor, after)) => {
                if let Some(group) = self.hosts.skippers.groups.of(&anchor) {
                    let id = group.id.clone();
                    self.skipper_group_move(&p.source, Some(&id), Some((&anchor, after)));
                    return true;
                }
                Some((anchor, after))
            }
            Some(Target::Tail) => None,
        };
        if !self.skipper_group_move(&p.source, None, None) {
            return true;
        }
        // Admiral has a fixed standalone position. A pinned member returns to Pinned.
        let list = &self.hosts.skippers;
        if p.pinned || list.pins.contains(&p.source) || self.hosts.shown != p.source.0 {
            return true;
        }
        let Some(source) = p.source.1 else { return true };
        let mut shown = self.skipper_scopes(false);
        shown.retain(|s| {
            let pin = (p.source.0.clone(), Some(s.clone()));
            !list.pins.contains(&pin) && list.groups.of(&pin).is_none()
        });
        let (Some(first), Some(last)) = (shown.first(), shown.last()) else {
            return true;
        };
        let (anchor, after) = match outside {
            Some(((_, Some(scope)), after)) => (scope, after),
            Some(_) => (first.clone(), false),
            None => (last.clone(), true),
        };
        if moved(&mut shown, &source, &anchor, after) {
            let mut all = self.skipper_scopes(true);
            if moved(&mut all, &source, &anchor, after) {
                self.save_skipper_order(all, cx);
            }
        }
        true
    }

    fn save_skipper_order(&mut self, order: Vec<String>, cx: &mut Context<Self>) {
        let route = self.hosts.generation;
        let remote = if self.remote() {
            let Some(c) = self.image_host() else { return };
            Some(c)
        } else {
            None
        };
        self.hosts.skippers.writing.insert(route);
        let before = std::mem::replace(&mut self.skippers_order, order.clone());
        self.bg_client(
            cx,
            move |_| async move {
                match remote {
                    Some(c) => data::skipper_edit(&c, SkipperEdit::SkippersOrder(order))
                        .await
                        .map(|s| s.skippers_order)
                        .map_err(|e| e.to_string()),
                    None => skiff_core::config::set_skiff_agent(
                        skiff_core::config::SkiffAgentKey::SkippersOrder(&order),
                    )
                    .map(|_| order)
                    .map_err(|e| e.to_string()),
                }
            },
            move |view, result, _| {
                view.hosts.skippers.writing.remove(&route);
                match result {
                    Ok(order) => view.skippers_order = order,
                    Err(e) => {
                        view.skippers_order = before;
                        view.error = Some(e);
                    }
                }
            },
        );
    }
}

// Capture identity before the daemon removes the row. Only an acknowledged
// user close takes a pin. Natural exits and takeover never pass through here.
#[derive(Default)]
pub struct ClosePins {
    by_id: std::collections::HashMap<String, Pin>,
    changed: Arc<std::sync::atomic::AtomicBool>,
}

impl ClosePins {
    pub fn closed(&self, id: &str) {
        if let Some(pin) = self.by_id.get(id) {
            match edit(|pins| pins.retain(|p| p != pin)) {
                Ok(_) => self.changed.store(true, std::sync::atomic::Ordering::Release),
                Err(e) => eprintln!("skiff-gpui: save pins: {e}"),
            }
        }
    }
}

impl Workspace {
    pub fn close_pins(&self, ids: &[String]) -> ClosePins {
        let mut by_id = std::collections::HashMap::new();
        for id in ids {
            let Some(i) = self.find(id) else { continue };
            let s = &self.screens[i].info;
            let scope = if s.coordinator {
                None
            } else if let Some(scope) = &s.skipper {
                Some(scope.clone())
            } else {
                continue;
            };
            let pin = (self.hosts.shown.clone(), scope);
            if self.hosts.skippers.pins.contains(&pin)
                && !self.screens.iter().any(|other| {
                    let info = &other.info;
                    info.id != *id
                        && match &pin.1 {
                            Some(scope) => Self::skipper_scope(info) == Some(scope.as_str()),
                            None => {
                                info.coordinator
                                    && !info.retiring
                                    && info.state != skiff_core::session::SessionState::Done
                            }
                        }
                })
            {
                by_id.insert(id.clone(), pin);
            }
        }
        ClosePins {
            by_id,
            changed: self.hosts.skippers.changed.clone(),
        }
    }

    pub fn close_sessions(&mut self, ids: Vec<String>) {
        self.send(crate::daemon::Command::End(self.close_pins(&ids), ids));
    }

    pub fn pins_changed(&self) -> bool {
        self.hosts
            .skippers
            .changed
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn sync_pins(&mut self) {
        if self
            .hosts
            .skippers
            .changed
            .swap(false, std::sync::atomic::Ordering::Acquire)
        {
            self.hosts.skippers.pins = read(store::get(PINS).as_deref());
        }
    }
}

impl Workspace {
    pub fn set_skippers_view(&mut self, on: bool) {
        // A menu or shortcut can supersede a click before the next frame.
        if self.skippers_view != on {
            self.tree_selection = Default::default();
            self.hosts.skippers.groups.clear_picks();
            self.latency.cancel_sidebar_frame();
        }
        self.skippers_view = on;
        if on {
            self.reload_skipper_groups();
        }
        store::save_sidebar_view(on);
    }

    // A pinned remote Skipper can be between sessions. Ask its own Host
    // for a takeover preview before starting a fleet, just as for a local fleet.
    pub fn start_remote_pin(&mut self, scope: &str, cx: &mut Context<Self>) {
        self.run_remote_pin(self.hosts.generation, scope.to_owned(), Vec::new(), cx);
    }

    pub fn run_remote_pin(
        &mut self,
        route: u64,
        scope: String,
        confirmed: Vec<skiff_client::fleet::Taken>,
        cx: &mut Context<Self>,
    ) {
        use skiff_client::fleet::{Taken, Task};
        if route != self.hosts.generation
            || !self.remote()
            || self.hosts.down
            || self.skipper_wanted.is_some()
            || self.skipper_of(&scope).is_some()
        {
            return;
        }
        let Some(c) = self.image_host() else {
            self.error = Some(i18n::tr("gpui.disconnected").into());
            return;
        };
        let cap = if scope.starts_with("fleet:") {
            Capability::skipper_run_fleets()
        } else {
            Capability::skipper_run()
        };
        if c.hello().require(&cap).is_err() {
            self.local_only(i18n::tr("settings.tab.skippers"));
            return;
        }
        self.skipper_wanted = Some(scope.clone());
        let target = scope.clone();
        self.bg_client(
            cx,
            move |_| async move {
                let result = if let Some(fleet) = target.strip_prefix("fleet:") {
                    let preview = data::fleet_takeover_preview(&c, fleet, None)
                        .await
                        .map_err(|e| e.to_string())?;
                    let taken: Vec<_> = preview
                        .into_iter()
                        .map(|p| Taken {
                            project: p.project,
                            session: p.session,
                            handoffs: p.handoffs,
                            tasks: p
                                .tasks
                                .into_iter()
                                .map(|t| Task {
                                    uid: t.uid,
                                    title: t.title,
                                })
                                .collect(),
                        })
                        .collect();
                    if !taken.is_empty() && taken != confirmed {
                        return Ok(Err(taken));
                    }
                    data::skipper_fleet(&c, fleet).await
                } else {
                    data::skipper_project(&c, &target).await
                };
                result.map(|s| Ok(s.id)).map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                if view.skipper_wanted.as_ref() != Some(&scope) {
                    return;
                }
                view.skipper_wanted = None;
                match result {
                    Ok(Ok(id)) if view.find(&id).is_some() => view.open_crew(Some(&id)),
                    Ok(Ok(_)) => view.skipper_wanted = Some(scope),
                    Ok(Err(taken)) if !view.hosts.background => {
                        view.confirm = Some(crate::ui::Confirm {
                            title: i18n::arg(
                                "skiffAgent.startFleetTitle",
                                "fleet",
                                scope.trim_start_matches("fleet:"),
                            ),
                            body: skiff_client::fleet::summary(&taken),
                            action: i18n::tr("menu.startFleetSkipper").into(),
                            act: Act::RemotePin(route, scope, taken),
                        });
                    }
                    Ok(Err(_)) => {}
                    Err(e) => view.error = Some(e),
                }
                cx.notify();
            },
        );
    }
}

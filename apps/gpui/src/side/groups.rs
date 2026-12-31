//! Skipper groups: a local split tree for Skippers of one Host. This client
//! keeps them, by Host and scope. The Host knows nothing about them.
use gpui::{prelude::*, *};
use skiff_core::{
    group::{Layout, SplitDir},
    session::SessionState,
};

use std::{cell::Cell, rc::Rc};

use super::skippers::{Pin, row_key};
use crate::{
    Keys, Workspace, drag, i18n, icons,
    store,
    ui::{Act, Entry, Renaming, item},
};

const KEY: &str = "skipper_groups";
/// The row key of a group head.
pub const ROW: &str = "skgroup:";

/// The member list remains in layout order. Weights are for old clients.
/// A scope of None is Admiral.
#[derive(Clone, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub host: Option<String>,
    /// Leaves use stable scope keys, never a Host session ID.
    pub layout: Layout,
    pub members: Vec<(Option<String>, f32)>,
    pub collapsed: bool,
    pub pinned: bool,
}

/// Admiral and a project named Admiral must be distinct.
fn scope_key(scope: &Option<String>) -> String {
    scope
        .as_ref()
        .map_or_else(|| "admiral".into(), |s| format!("scope:{s}"))
}

fn default_layout(keys: &[String]) -> Layout {
    if keys.len() <= 4 {
        return drag::block(keys);
    }
    // Larger local groups have no daemon pane limit. Divide into balanced
    // bands, each using the same small layouts as Tree.
    let (top, bottom) = keys.split_at(keys.len().div_ceil(2));
    drag::split(SplitDir::Col, default_layout(top), default_layout(bottom))
}

fn map_leaves(layout: &mut Layout, f: &mut impl FnMut(&str) -> String) {
    match layout {
        Layout::Pane { session } => *session = f(session),
        Layout::Split { a, b, .. } => {
            map_leaves(a, f);
            map_leaves(b, f);
        }
    }
}

impl Group {
    fn has(&self, pin: &Pin) -> bool {
        self.host == pin.0 && self.members.iter().any(|(scope, _)| *scope == pin.1)
    }

    fn keys(&self) -> Vec<String> {
        self.members.iter().map(|m| scope_key(&m.0)).collect()
    }

    /// Preserve split positions on reorder. A change of size gets the
    /// default shape unless the user arranged the group by hand.
    fn sync_layout(&mut self) {
        let keys = self.keys();
        let old = self.layout.sessions();
        if old == keys {
            return;
        }
        if old.len() != keys.len() && self.layout == default_layout(&old) {
            self.layout = default_layout(&keys);
            return;
        }
        if let Some(at) = keys.iter().position(|k| !old.contains(k)) {
            if keys.len() == old.len() + 1 && old.iter().all(|k| keys.contains(k)) {
                // Insert next to the drop anchor without resetting other dividers.
                let i = at.saturating_sub(1);
                drag::replace(&mut self.layout, &old[i], drag::block(&keys[i..i + 2]));
            } else {
                self.layout = default_layout(&keys);
            }
            return;
        }
        for key in old.iter().filter(|k| !keys.contains(k)) {
            if let Some(rest) = self.layout.without(key) {
                self.layout = rest;
            }
        }
        let mut order = keys.into_iter();
        map_leaves(&mut self.layout, &mut |_| order.next().unwrap());
    }

    fn set_layout(&mut self, layout: Layout) {
        let order = layout.sessions();
        self.members
            .sort_by_key(|m| order.iter().position(|k| *k == scope_key(&m.0)));
        self.layout = layout;
    }
}

/// Snapshot used for hit testing and for checking a drop against the
/// current Host, live sessions, focus and child split.
#[derive(PartialEq)]
pub(crate) struct RegionDrag {
    group: Group,
    live: Vec<(String, String)>,
    active: String,
    split: Option<Layout>,
}

impl RegionDrag {
    pub(crate) fn saved(&self) -> &Layout {
        &self.group.layout
    }

    pub(crate) fn member(&self, session: &str) -> Option<&str> {
        self.live
            .iter()
            .find(|(_, id)| id == session)
            .map(|m| m.0.as_str())
    }

    /// Collapse offline branches only in the projection. Edits always
    /// operate on the complete tree so reconnect restores those branches.
    pub(crate) fn visible(&self, layout: &Layout) -> Option<Layout> {
        let mut out = layout.clone();
        for key in layout.sessions() {
            if !self.live.iter().any(|m| m.0 == key) {
                out = out.without(&key)?;
            }
        }
        Some(out)
    }

    /// A split with one live branch has no divider in the projected
    /// tree. Follow that branch without consuming a displayed path step.
    fn divider(&self, mut path: &str) -> Divider {
        let has_live = |node: &Layout| {
            node.sessions()
                .iter()
                .any(|key| self.live.iter().any(|m| &m.0 == key))
        };
        let mut saved = String::new();
        let mut node = self.saved();
        while let Layout::Split { a, b, .. } = node {
            let second = match (has_live(a), has_live(b)) {
                (false, false) => return Divider::Inactive,
                (false, true) => true,
                (true, false) => false,
                (true, true) if path.is_empty() => return Divider::Group(saved),
                (true, true) => {
                    let right = path.starts_with('b');
                    path = &path[1..];
                    right
                }
            };
            saved.push(if second { 'b' } else { 'a' });
            node = if second { b } else { a };
        }
        match node {
            Layout::Pane { session } => Divider::Child(session.clone(), path.to_owned()),
            _ => Divider::Inactive,
        }
    }

    fn regions(&self) -> Option<Layout> {
        let mut out = self.visible(self.saved())?;
        map_leaves(&mut out, &mut |key| {
            self.live.iter().find(|m| m.0 == key).unwrap().1.clone()
        });
        Some(out)
    }
}

enum Divider {
    Group(String),
    Child(String, String),
    Inactive,
}

/// Keep the preview separate from the stored list. A Host switch or
/// session replacement during the drag must not commit a different tree.
struct Resize {
    start: RegionDrag,
    divider: Divider,
    preview: Layout,
}

/// What a group's menu and keys do.
#[derive(Clone, PartialEq)]
pub enum Op {
    Rename,
    Pin(bool),
    Ungroup,
    Remove(Pin),
    /// A member selection must still name the group when the menu action runs.
    Selected(Vec<Pin>, Box<Op>),
}

#[derive(Default)]
pub struct Groups {
    pub list: Vec<Group>,
    resize: Option<Resize>,
    /// Picks span Hosts. Only a group must belong to one Host.
    pub picks: Vec<Pin>,
    anchor: Option<Pin>,
    /// Where each head was drawn, for a head drag.
    heads: std::cell::RefCell<Vec<(String, Rc<Cell<Bounds<Pixels>>>)>>,
    press: Option<HeadPress>,
}

/// A press on a group head: a drag moves the group among its Host's groups.
struct HeadPress {
    id: String,
    name: String,
    start: Pixels,
    pointer: Option<Point<Pixels>>,
    mark: Option<(String, bool)>,
    cancelled: bool,
}

/// Change the stored list, not this window's copy: another window's edits stay.
fn edit(change: impl FnOnce(&mut Vec<Group>)) -> anyhow::Result<Vec<Group>> {
    let mut list = Vec::new();
    store::update(KEY, |old| {
        list = read(old);
        change(&mut list);
        for group in &mut list {
            group.sync_layout();
        }
        Ok(Some(write(&list)))
    })?;
    Ok(list)
}

/// Take the rows out of their groups. A group with one member left goes.
fn leave(list: &mut Vec<Group>, pins: &[Pin]) {
    for g in list.iter_mut() {
        let host = g.host.clone();
        g.members
            .retain(|(scope, _)| !pins.iter().any(|p| p.0 == host && p.1 == *scope));
    }
    list.retain(|g| g.members.len() >= 2);
}

fn find<'a>(list: &'a mut [Group], id: &str) -> Option<&'a mut Group> {
    list.iter_mut().find(|g| g.id == id)
}

/// Move the saved share with its owner. Remove singleton groups only after
/// reinsertion, so reordering a pair keeps the group and its pin.
fn move_member(list: &mut Vec<Group>, source: &Pin, to: &str, anchor: Option<(&Pin, bool)>) {
    let Some(index) = list.iter().position(|g| g.id == to && g.host == source.0) else {
        return;
    };
    if let Some((pin, _)) = anchor
        && (pin == source || !list[index].has(pin))
    {
        return;
    }
    let member = list
        .iter_mut()
        .filter(|g| g.host == source.0)
        .find_map(|g| {
            let i = g.members.iter().position(|(scope, _)| *scope == source.1)?;
            Some(g.members.remove(i))
        })
        .unwrap_or_else(|| (source.1.clone(), 1.));
    let members = &mut list[index].members;
    let at = anchor
        .and_then(|(pin, after)| {
            members.iter().position(|(scope, _)| *scope == pin.1)
                .map(|i| i + usize::from(after))
        })
        .unwrap_or(members.len());
    members.insert(at, member);
    list.retain(|g| g.members.len() >= 2);
}

fn move_group(list: &mut Vec<Group>, source: &str, anchor: &str, after: bool) {
    let (Some(i), Some(j)) = (
        list.iter().position(|g| g.id == source),
        list.iter().position(|g| g.id == anchor),
    ) else {
        return;
    };
    let at = j + usize::from(after);
    if at == i || at == i + 1 {
        return;
    }
    let g = list.remove(i);
    list.insert(at - usize::from(at > i), g);
}

fn read_group(row: &serde_json::Value) -> Option<Group> {
    let mut members: Vec<(Option<String>, f32)> = Vec::new();
    for m in row.get("members")?.as_array()? {
        let scope = match m.get("scope") {
            Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(scope)) => Some(scope.clone()),
            _ => continue,
        };
        let weight = m.get("weight").and_then(|w| w.as_f64()).unwrap_or(1.) as f32;
        if !members.iter().any(|(s, _)| *s == scope) {
            members.push((
                scope,
                if weight.is_finite() {
                    weight.clamp(0.05, 20.)
                } else {
                    1.
                },
            ));
        }
    }
    if members.len() < 2 {
        return None;
    }
    let keys: Vec<_> = members.iter().map(|m| scope_key(&m.0)).collect();
    let mut layout = row
        .get("layout")
        .and_then(|v| serde_json::from_value::<Layout>(v.clone()).ok())
        .filter(|l| {
            let leaves = l.sessions();
            leaves.len() == keys.len() && keys.iter().all(|k| leaves.contains(k))
        })
        .unwrap_or_else(|| {
            let mut layout = default_layout(&keys);
            // Only a legacy pair has a single divider with the same meaning.
            if members.len() == 2
                && let Layout::Split { ratio, .. } = &mut layout
            {
                *ratio = members[0].1 / (members[0].1 + members[1].1);
            }
            layout
        });
    layout.clamp_ratios();
    let order = layout.sessions();
    members.sort_by_key(|m| order.iter().position(|k| *k == scope_key(&m.0)));
    Some(Group {
        layout,
        id: row.get("id")?.as_str()?.to_owned(),
        name: row.get("name")?.as_str()?.to_owned(),
        host: row.get("host").and_then(|h| h.as_str()).map(str::to_owned),
        members,
        collapsed: row
            .get("collapsed")
            .and_then(|c| c.as_bool())
            .unwrap_or(false),
        pinned: row.get("pinned").and_then(|c| c.as_bool()).unwrap_or(false),
    })
}

fn read(text: Option<&str>) -> Vec<Group> {
    let Some(Ok(rows)) = text.map(serde_json::from_str::<Vec<serde_json::Value>>) else {
        return Vec::new();
    };
    let mut out: Vec<Group> = Vec::new();
    for g in rows.iter().filter_map(read_group) {
        if !out.iter().any(|o| o.id == g.id) {
            out.push(g);
        }
    }
    out
}

fn write(groups: &[Group]) -> String {
    let rows: Vec<serde_json::Value> = groups
        .iter()
        .map(|g| {
            let members: Vec<serde_json::Value> = g
                .members
                .iter()
                .map(|(scope, weight)| serde_json::json!({ "scope": scope, "weight": weight }))
                .collect();
            serde_json::json!({
                "id": g.id,
                "name": g.name,
                "host": g.host,
                "members": members,
                "layout": g.layout,
                "collapsed": g.collapsed,
                "pinned": g.pinned,
            })
        })
        .collect();
    serde_json::Value::Array(rows).to_string()
}

impl Groups {
    pub fn load() -> Self {
        Self {
            list: read(store::get(KEY).as_deref()),
            ..Self::default()
        }
    }

    pub fn of(&self, pin: &Pin) -> Option<&Group> {
        self.list.iter().find(|g| g.has(pin))
    }

    pub fn picked(&self, pin: &Pin) -> bool {
        self.picks.contains(pin)
    }

    fn pick(&mut self, pin: &Pin, lit: Option<Pin>, order: &[Pin], range: bool) {
        let lit = lit.filter(|p| order.contains(p));
        if range {
            let index = |p: &Pin| order.iter().position(|row| row == p);
            let Some(to) = index(pin) else { return };
            let from = self.anchor.as_ref().and_then(index)
                .or_else(|| lit.as_ref().and_then(index))
                .unwrap_or(to);
            self.picks = order[from.min(to)..=from.max(to)].to_vec();
            self.anchor = Some(order[from].clone());
        } else {
            if self.picks.is_empty()
                && let Some(lit) = lit.filter(|l| l != pin)
            {
                self.picks.push(lit);
            }
            if let Some(i) = self.picks.iter().position(|p| p == pin) {
                self.picks.remove(i);
            } else {
                self.picks.push(pin.clone());
            }
            self.anchor = Some(pin.clone());
        }
    }

    fn can_group(&self) -> bool {
        self.picks.len() >= 2
            && self
                .picks
                .iter()
                .enumerate()
                .all(|(i, pin)| pin.0 == self.picks[0].0 && !self.picks[..i].contains(pin))
    }

    pub(crate) fn clear_picks(&mut self) {
        self.picks.clear();
        self.anchor = None;
    }

    pub(super) fn head_at(&self, pos: Point<Pixels>) -> Option<&Group> {
        let heads = self.heads.borrow();
        let (id, _) = heads.iter().find(|(_, b)| b.get().contains(&pos))?;
        self.list.iter().find(|g| g.id == *id)
    }

    /// A new draw of the Skippers list starts.
    pub(super) fn begin_draw(&self) {
        self.heads.borrow_mut().clear();
    }
}

/// Compare saved scopes, including Admiral and stopped members, in any pick order.
fn exact_group<'a>(list: &'a [Group], picks: &[Pin]) -> Option<&'a Group> {
    list.iter()
        .find(|g| g.members.len() == picks.len() && picks.iter().all(|pin| g.has(pin)))
}

fn pin_name(pin: &Pin) -> String {
    pin.1
        .as_deref()
        .unwrap_or("Admiral")
        .trim_start_matches("fleet:")
        .to_owned()
}

impl Workspace {
    fn edit_skipper_groups(&mut self, change: impl FnOnce(&mut Vec<Group>)) {
        match edit(change) {
            Ok(list) => self.hosts.skippers.groups.list = list,
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// The stored list again: another window can change it.
    pub fn reload_skipper_groups(&mut self) {
        self.hosts.skippers.groups.list = read(store::get(KEY).as_deref());
    }

    fn pin_key(&self, pin: &Pin) -> String {
        let i = self.pin_session(pin);
        row_key(pin, i.map(|i| self.screens[i].info.id.as_str()))
    }

    /// A click on a Skippers row. Ctrl or ⌘ adds or removes the row. Shift
    /// takes the rows from the anchor. False: a plain click.
    pub fn skipper_pick(&mut self, pin: &Pin, m: Modifiers) -> bool {
        let primary = crate::keys::primary_gesture(m);
        self.reload_skipper_groups();
        let lit = self.hosts.skippers.pressed_current.take();
        if !m.shift && !primary {
            self.hosts.skippers.groups.clear_picks();
            return false;
        }
        let order = self.skipper_pick_order();
        self.pick_skipper_row(pin, lit, &order, m.shift);
        true
    }

    fn skipper_pick_order(&self) -> Vec<Pin> {
        self.hosts.skippers.row_order().into_iter()
            .filter(|p| self.hosts.up(p.0.as_deref()))
            .collect()
    }

    fn pick_skipper_row(&mut self, pin: &Pin, lit: Option<Pin>, order: &[Pin], range: bool) {
        if !order.contains(pin)
            || !self.host_route(&pin.0).is_some_and(|r| self.focus_route(r))
        {
            return;
        }
        let key = self.pin_key(pin);
        self.hosts.skippers.groups.pick(pin, lit, order, range);
        self.current = Some(key);
        self.keys = Keys::Tree;
    }

    pub(crate) fn skipper_selection_key(&mut self, key: &str, row: &str) -> bool {
        if !matches!(key, "up" | "down" | "space") {
            return false;
        }
        let order = self.skipper_pick_order();
        // A session key (including Admiral's) is local to the current Host.
        let Some(i) = order.iter().position(|p| {
            p.0 == self.hosts.shown && self.pin_key(p) == row
        }) else {
            return false;
        };
        let next = match key {
            "up" => i.checked_sub(1),
            "down" => Some(i + 1),
            _ => Some(i),
        };
        let Some(pin) = next.and_then(|n| order.get(n)) else { return true };
        self.pick_skipper_row(pin, Some(order[i].clone()), &order, key != "space");
        if let Some(index) = self.hosts.skippers.pins.iter().position(|p| p == pin) {
            self.hosts.skippers.scroll.scroll_to_item(index);
        } else {
            self.tree_selection.reveal.set(true);
        }
        true
    }

    pub(super) fn skipper_selection_menu(&mut self, pin: &Pin, at: Point<Pixels>) -> bool {
        let groups = &self.hosts.skippers.groups;
        if !groups.picked(pin) || groups.picks.len() < 2 {
            return false;
        }
        self.reload_skipper_groups();
        let groups = &self.hosts.skippers.groups;
        if let Some(g) = exact_group(&groups.list, &groups.picks) {
            let id = g.id.clone();
            self.skipper_group_menu(&id, at);
            return true;
        }
        let title = i18n::arg("gpui.skippersSelected", "count", groups.picks.len());
        let mut action = item(
            "code-group",
            i18n::tr("gpui.skipperGroupSelected"),
            None,
            Act::GroupSkippers(groups.picks.clone()),
        );
        if !groups.can_group() {
            action.disabled = true;
            action.hint = i18n::tr("gpui.skipperGroupHost").into();
        }
        self.open_ctx(title, vec![Entry::Item(action)], at, self.project_color(None));
        true
    }

    /// Enter uses the current selection. A menu must still target the same rows.
    pub(crate) fn group_picked(&mut self, expected: Option<&[Pin]>) {
        let groups = &self.hosts.skippers.groups;
        let picks = &groups.picks;
        if !groups.can_group() || expected.is_some_and(|pins| pins != picks.as_slice()) {
            return;
        }
        if exact_group(&groups.list, picks).is_some() {
            if expected.is_none() {
                // If another window removed the group, do not recreate it.
                self.reload_skipper_groups();
                self.focus_picked_group();
            }
            return;
        }
        let host = picks[0].0.clone();
        let name = picks.iter().map(pin_name).collect::<Vec<_>>().join(" + ");
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let id = format!("{stamp:x}");
        let group = Group {
            id,
            name,
            host,
            layout: default_layout(&picks.iter().map(|p| scope_key(&p.1)).collect::<Vec<_>>()),
            members: picks.iter().map(|p| (p.1.clone(), 1.)).collect(),
            collapsed: false,
            pinned: false,
        };
        let mut created = false;
        let result = edit(|list| {
            // Check the affected groups under the lock before moving any member.
            if exact_group(list, picks).is_some()
                || picks
                    .iter()
                    .any(|pin| groups.of(pin) != list.iter().find(|g| g.has(pin)))
            {
                return;
            }
            leave(list, picks);
            list.push(group);
            created = true;
        });
        match result {
            Ok(list) => self.hosts.skippers.groups.list = list,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        }
        if created || expected.is_none() {
            self.focus_picked_group();
        }
    }

    fn focus_picked_group(&mut self) {
        let groups = &mut self.hosts.skippers.groups;
        if let Some(g) = exact_group(&groups.list, &groups.picks) {
            let id = g.id.clone();
            groups.clear_picks();
            self.show_skipper_group(&id);
        }
    }

    /// The group's first live Skipper takes the focus. The head row keeps the keys.
    pub fn show_skipper_group(&mut self, id: &str) {
        let Some(g) = self.hosts.skippers.groups.list.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        // Panes come only from the Host on screen.
        if self.hosts.shown != g.host {
            let Some(route) = self.host_route(&g.host) else {
                return;
            };
            self.focus_route(route);
            if self.hosts.shown != g.host {
                return;
            }
        }
        let on_screen = self
            .shown_skipper_group()
            .is_some_and(|(gi, _)| self.hosts.skippers.groups.list[gi].id == g.id);
        if !on_screen {
            let first = g
                .members
                .iter()
                .find_map(|(scope, _)| self.pin_session(&(g.host.clone(), scope.clone())));
            if let Some(i) = first {
                let session = self.screens[i].info.id.clone();
                self.tree_selection = Default::default();
                // An explicit local group selection takes precedence over a
                // daemon group that also contains the focused session.
                self.group = None;
                self.select(&session);
            }
        }
        self.current = Some(format!("{ROW}{id}"));
        self.keys = Keys::Tree;
    }

    fn fold_skipper_group(&mut self, id: &str, open: Option<bool>) {
        self.edit_skipper_groups(|list| {
            if let Some(g) = find(list, id) {
                g.collapsed = open.map_or(!g.collapsed, |open| !open);
            }
        });
    }

    pub fn rename_skipper_group(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.edit_skipper_groups(|list| {
            if let Some(g) = find(list, id) {
                g.name = name.to_owned();
            }
        });
    }

    pub fn skipper_group_op(&mut self, id: String, op: Op) {
        let (op, selection) = match op {
            Op::Selected(picks, op) => {
                if self.hosts.skippers.groups.picks != picks {
                    return;
                }
                self.reload_skipper_groups();
                (*op, Some(picks))
            }
            op => (op, None),
        };
        let valid = |list: &[Group]| match &selection {
            Some(picks) => exact_group(list, picks).is_some_and(|g| g.id == id),
            None => list.iter().any(|g| g.id == id),
        };
        if !valid(&self.hosts.skippers.groups.list) {
            return;
        }
        match op {
            Op::Selected(..) => return,
            Op::Rename => self.start_rename(Renaming::SkipperGroup(id)),
            Op::Pin(on) => self.edit_skipper_groups(|list| {
                if valid(list)
                    && let Some(g) = find(list, &id)
                {
                    g.pinned = on;
                }
            }),
            Op::Ungroup => {
                self.edit_skipper_groups(|list| {
                    if valid(list) {
                        list.retain(|g| g.id != id);
                    }
                });
                if selection.is_some()
                    && !self.hosts.skippers.groups.list.iter().any(|g| g.id == id)
                {
                    self.hosts.skippers.groups.clear_picks();
                }
                self.leave_skipper_head(&id);
            }
            Op::Remove(pin) => {
                self.edit_skipper_groups(|list| {
                    if list.iter().any(|g| g.id == id && g.has(&pin)) {
                        leave(list, &[pin]);
                    }
                });
                self.leave_skipper_head(&id);
            }
        }
    }

    /// A head row that went gives the keys to the focused session's row.
    fn leave_skipper_head(&mut self, id: &str) {
        let gone = !self.hosts.skippers.groups.list.iter().any(|g| g.id == id);
        if gone && self.current.as_deref() == Some(format!("{ROW}{id}").as_str()) {
            self.current = self.active.as_ref().map(|a| format!("session:{a}"));
        }
    }

    pub fn skipper_group_menu(&mut self, id: &str, at: Point<Pixels>) {
        let Some(g) = self.hosts.skippers.groups.list.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        let groups = &self.hosts.skippers.groups;
        let selected = groups.can_group()
            && exact_group(&groups.list, &groups.picks).is_some_and(|group| group.id == id);
        let act = |op: Op| {
            let op = if selected {
                Op::Selected(groups.picks.clone(), Box::new(op))
            } else {
                op
            };
            Act::SkipperGroup(g.id.clone(), op)
        };
        let pin = if g.pinned { "skippers.unpin" } else { "skippers.pin" };
        let entries = vec![
            Entry::Item(item(
                "tools-pencil",
                i18n::tr("gpui.skipperGroupRename"),
                Some("r"),
                act(Op::Rename),
            )),
            Entry::Item(item("view-pin", i18n::tr(pin), None, act(Op::Pin(!g.pinned)))),
            Entry::Item(item(
                "code-ungroup",
                i18n::tr("menu.ungroup"),
                Some("w"),
                act(Op::Ungroup),
            )),
        ];
        self.open_ctx(g.name.clone(), entries, at, self.project_color(None));
    }

    /// The entry that takes a member row out of its group, for the row's menu.
    pub(super) fn skipper_group_entry(&self, pin: &Pin) -> Option<Entry> {
        let g = self.hosts.skippers.groups.of(pin)?;
        Some(Entry::Item(item(
            "code-ungroup",
            i18n::tr("cmd.removeFromGroup"),
            Some("w"),
            Act::SkipperGroup(g.id.clone(), Op::Remove(pin.clone())),
        )))
    }

    pub(crate) fn current_skipper_group(&self) -> Option<&str> {
        if !self.skippers_view {
            return None;
        }
        self.current.as_deref()?.strip_prefix(ROW)
    }

    /// Resolve a row through the shown Host. Session IDs alone do not
    /// identify a Skipper across Hosts or after a restart.
    pub(crate) fn skipper_member_group(&self, session: &str) -> Option<&Group> {
        let i = self.find(session)?;
        let scope = if self.admiral() == Some(i) {
            None
        } else {
            Some(Self::skipper_scope(&self.screens[i].info)?.to_owned())
        };
        let pin = (self.hosts.shown.clone(), scope);
        if self.pin_session(&pin) != Some(i) {
            return None;
        }
        self.hosts.skippers.groups.of(&pin)
    }

    /// A split child has no Skippers row. Its owner is the list stop.
    pub(crate) fn active_skipper_owner(&self) -> Option<&str> {
        let active = self.active.as_deref()?;
        if self.ledger_split_child().as_deref() == Some(active) {
            self.ledger_view()
        } else {
            Some(active)
        }
    }

    pub(crate) fn skipper_head_shown(&self) -> bool {
        self.group.is_none()
            && self.current_skipper_group().is_some_and(|head| {
                self.active_skipper_owner()
                    .and_then(|id| self.skipper_member_group(id))
                    .is_some_and(|g| g.id == head)
            })
    }

    /// Keyboard navigation has already selected the Host by route. Never
    /// switch Hosts again for a stale head. A head without live members
    /// keeps the keys so Enter cannot reach the previously shown pane.
    pub(crate) fn land_skipper_group(&mut self, id: &str, enter: bool) {
        if self.hosts.down
            || self.hosts.background
            || !self
                .hosts
                .skippers
                .groups
                .list
                .iter()
                .any(|g| g.id == id && g.host == self.hosts.shown)
        {
            return;
        }
        self.close_preview();
        self.current = Some(format!("{ROW}{id}"));
        self.keys = Keys::Tree;
        if !self.skipper_head_shown() {
            self.show_skipper_group(id);
        }
        if enter
            && self.skipper_head_shown()
            && let Some(active) = self.active.clone()
        {
            self.focus_pane_key(&active);
        }
    }

    /// The keys of the Skippers list that groups use. True: the key is used.
    pub fn skipper_group_key(&mut self, key: &str, plain: bool) -> bool {
        if !self.skippers_view || !plain {
            return false;
        }
        let picks = self.hosts.skippers.groups.picks.len();
        if key == "enter" && picks >= 2 {
            self.group_picked(None);
            return true;
        }
        if key == "escape" && picks > 0 {
            self.hosts.skippers.groups.clear_picks();
            return true;
        }
        let Some(id) = self.current_skipper_group().map(str::to_owned) else {
            return false;
        };
        match key {
            "enter" => self.land_skipper_group(&id, true),
            "space" => self.fold_skipper_group(&id, None),
            "left" | "right" => self.fold_skipper_group(&id, Some(key == "right")),
            "f2" => self.rename_key(),
            "escape" => return false,
            _ => {}
        }
        true
    }

    /// Close pane in a Skipper group. On the head row, the group goes. On a
    /// member row or in a member's pane, that Skipper leaves the group.
    pub fn skipper_ungroup_key(&mut self) -> bool {
        if self.group.is_some() {
            return false;
        }
        if self.keys == Keys::Tree {
            if !self.skippers_view {
                return false;
            }
            let groups = &self.hosts.skippers.groups;
            if groups.picks.len() >= 2 && !groups.can_group() {
                return true;
            }
            let Some(row) = self.current.clone() else {
                return false;
            };
            if let Some(id) = row.strip_prefix(ROW) {
                self.skipper_group_op(id.to_owned(), Op::Ungroup);
                return true;
            }
            let host = self.hosts.shown.clone();
            let member = self.hosts.skippers.groups.list.iter().find_map(|g| {
                let (scope, _) = g
                    .members
                    .iter()
                    .find(|(scope, _)| g.host == host && self.pin_key(&(host.clone(), scope.clone())) == row)?;
                Some((g.id.clone(), (host.clone(), scope.clone())))
            });
            let Some((id, pin)) = member else {
                return false;
            };
            self.skipper_group_op(id, Op::Remove(pin));
            return true;
        }
        if self.keys != Keys::Terminal {
            return false;
        }
        let Some((gi, live)) = self.shown_skipper_group() else {
            return false;
        };
        let Some(active) = self.active.clone() else {
            return false;
        };
        // The split's child closes as a pane does.
        let Some((key, _)) = live.iter().find(|(_, id)| *id == active) else {
            return false;
        };
        let g = &self.hosts.skippers.groups.list[gi];
        let Some((scope, _)) = g.members.iter().find(|m| scope_key(&m.0) == *key) else {
            return false;
        };
        let (id, pin) = (g.id.clone(), (g.host.clone(), scope.clone()));
        self.skipper_group_op(id, Op::Remove(pin));
        true
    }

    /// The group on screen and its live members: scope key and
    /// current session. Only the shown Host's sessions count, so a key
    /// never goes to a session of another Host.
    fn shown_skipper_group(&self) -> Option<(usize, Vec<(String, String)>)> {
        if self.group.is_some() || self.hosts.background {
            return None;
        }
        let host = &self.hosts.shown;
        let active = self.active.as_deref()?;
        let view = self
            .ledger_view()
            .filter(|_| self.ledger_split_child().as_deref() == Some(active));
        for (gi, g) in self.hosts.skippers.groups.list.iter().enumerate() {
            if g.host != *host {
                continue;
            }
            let live: Vec<(String, String)> = g
                .members
                .iter()
                .filter_map(|(scope, _)| {
                    let i = self.pin_session(&(host.clone(), scope.clone()))?;
                    Some((scope_key(scope), self.screens[i].info.id.clone()))
                })
                .collect();
            let has = |id: &str| live.iter().any(|(_, s)| s == id);
            if live.len() >= 2 && (has(active) || view.is_some_and(has)) {
                return Some((gi, live));
            }
        }
        None
    }

    pub(crate) fn skipper_regions(&self) -> Option<RegionDrag> {
        let (gi, live) = self.shown_skipper_group()?;
        let mut drag = RegionDrag {
            group: self.hosts.skippers.groups.list[gi].clone(),
            live,
            active: self.active.clone()?,
            split: self.ledger_split(),
        };
        if self.divider.is_some()
            && let Some(resize) = &self.hosts.skippers.groups.resize
            && resize.start == drag
        {
            drag.group.layout = resize.preview.clone();
        }
        Some(drag)
    }

    /// Check the stored layout under the lock. Keep unrelated edits from
    /// other windows, including pin, fold and name changes.
    pub(crate) fn save_regions(&mut self, drag: &RegionDrag, layout: Layout) {
        self.edit_skipper_groups(|list| {
            let Some(g) = find(list, &drag.group.id) else {
                return;
            };
            if g.host == drag.group.host
                && g.members == drag.group.members
                && g.layout == drag.group.layout
            {
                g.set_layout(layout);
            }
        });
    }

    pub fn skipper_group_layout(&self) -> Option<Layout> {
        let drag = self.skipper_regions()?;
        let mut regions = drag.regions()?;
        if let (Some(owner), Some(split)) = (self.ledger_view(), drag.split) {
            drag::replace(&mut regions, owner, split);
        }
        Some(regions)
    }

    pub fn skipper_group_ids(&self) -> Option<Vec<String>> {
        Some(self.skipper_group_layout()?.sessions())
    }

    /// Use the outer tree before substituting the child split. Its entire
    /// rectangle belongs to the owner, including the child dock.
    pub fn skipper_group_region(&self, at: Bounds<Pixels>) -> Option<(String, Bounds<Pixels>)> {
        let regions = self.skipper_regions()?.regions()?;
        drag::region_bounds(&regions, self.ledger_view()?, at)
    }

    pub(crate) fn begin_region_resize(&mut self, path: &str) {
        self.hosts.skippers.groups.resize = self.skipper_regions().map(|start| Resize {
            divider: start.divider(path),
            preview: start.saved().clone(),
            start,
        });
    }

    pub fn skipper_group_divider(&mut self, at: Bounds<Pixels>, to: Point<Pixels>) -> bool {
        if let Some(Resize {
            divider: Divider::Group(path),
            preview,
            ..
        }) = &mut self.hosts.skippers.groups.resize
        {
            crate::view::resize_split(preview, path, at, to);
            return true;
        }
        let Some(resize) = &self.hosts.skippers.groups.resize else {
            return false;
        };
        let start = &resize.start;
        if let Divider::Child(owner, inner) = &resize.divider
            && let Some((gi, live)) = self.shown_skipper_group()
            && self.hosts.skippers.groups.list[gi] == start.group
            && live == start.live
            && self.active.as_ref() == Some(&start.active)
            && self.ledger_view().and_then(|id| start.member(id)) == Some(owner.as_str())
            && self.ledger_split().map(|s| s.sessions())
                == start.split.as_ref().map(Layout::sessions)
        {
            let inner = inner.clone();
            self.ledger_drag_divider(&inner, at, to);
        }
        true
    }

    pub fn skipper_group_drop(&mut self) -> bool {
        let Some(resize) = self.hosts.skippers.groups.resize.take() else {
            return false;
        };
        if resize.preview != resize.start.group.layout
            && self.skipper_regions().as_ref() == Some(&resize.start)
        {
            self.save_regions(&resize.start, resize.preview);
        }
        true
    }

    fn arm_group_head(&mut self, id: &str, y: Pixels) {
        self.clear_skipper_press();
        let groups = &mut self.hosts.skippers.groups;
        let Some((name, host)) = groups
            .list
            .iter()
            .find(|g| g.id == id)
            .map(|g| (g.name.clone(), g.host.clone()))
        else {
            return;
        };
        if groups.list.iter().filter(|g| g.host == host).count() < 2 {
            return;
        }
        groups.press = Some(HeadPress {
            id: id.to_owned(),
            name,
            start: y,
            pointer: None,
            mark: None,
            cancelled: false,
        });
    }

    /// The head under the pointer, of the same Host, and the half the pointer is in.
    fn group_head_target(&self, pos: Point<Pixels>) -> Option<(String, bool)> {
        let groups = &self.hosts.skippers.groups;
        let p = groups.press.as_ref()?;
        if !self.tree_scroll.bounds().contains(&pos) {
            return None;
        }
        let host = &groups.list.iter().find(|g| g.id == p.id)?.host;
        let heads = groups.heads.borrow();
        let (id, bounds) = heads.iter().find(|(_, b)| b.get().contains(&pos))?;
        if *id == p.id || groups.list.iter().find(|g| g.id == *id)?.host != *host {
            return None;
        }
        Some((id.clone(), pos.y >= bounds.get().center().y))
    }

    pub(super) fn move_group_head(&mut self, e: &MouseMoveEvent) -> bool {
        let Some(p) = &self.hosts.skippers.groups.press else {
            return false;
        };
        if !e.dragging() {
            self.hosts.skippers.groups.press = None;
            return true;
        }
        if p.cancelled || p.pointer.is_none() && (e.position.y - p.start).abs() < px(5.) {
            return false;
        }
        let target = self.group_head_target(e.position);
        if let Some(p) = &mut self.hosts.skippers.groups.press {
            p.pointer = Some(e.position);
            p.mark = target;
        }
        true
    }

    /// None: no head is pressed. Some(true): the release ended a drag.
    pub(super) fn release_group_head(&mut self, pos: Point<Pixels>) -> Option<bool> {
        self.hosts.skippers.groups.press.as_ref()?;
        let target = self.group_head_target(pos);
        let p = self.hosts.skippers.groups.press.take()?;
        if p.cancelled || !self.skippers_view || self.ctx.is_some() {
            return Some(true);
        }
        if p.pointer.is_none() {
            return Some(false);
        }
        if let Some((anchor, after)) = target {
            self.edit_skipper_groups(|list| move_group(list, &p.id, &anchor, after));
        }
        Some(true)
    }

    pub(super) fn clear_group_head(&mut self) -> bool {
        self.hosts.skippers.groups.press.take().is_some()
    }

    pub(super) fn cancel_group_head(&mut self) -> bool {
        let Some(p) = &mut self.hosts.skippers.groups.press else {
            return false;
        };
        p.cancelled = true;
        p.mark = None;
        true
    }

    /// Where the dragged head's name shows, and the name.
    pub(super) fn group_head_ghost(&self) -> Option<(Point<Pixels>, String)> {
        let p = self.hosts.skippers.groups.press.as_ref()?;
        if p.cancelled {
            return None;
        }
        Some((p.pointer?, p.name.clone()))
    }

    /// A heading appends, a member inserts, and a loose row or the tail removes.
    /// Do not reorder the Host if the local change failed or another window
    /// changed either group while the pointer was down.
    pub(super) fn skipper_group_move(
        &mut self,
        source: &Pin,
        to: Option<&str>,
        anchor: Option<(&Pin, bool)>,
    ) -> bool {
        let groups = &self.hosts.skippers.groups;
        let from = groups.of(source).cloned();
        if from.is_none() && to.is_none() {
            return true;
        }
        let target = groups.list.iter().find(|g| Some(g.id.as_str()) == to).cloned();
        let mut applied = false;
        let result = edit(|list| {
            if list.iter().find(|g| g.has(source)) != from.as_ref()
                || list.iter().find(|g| Some(g.id.as_str()) == to) != target.as_ref()
            {
                return;
            }
            match to {
                Some(id) => move_member(list, source, id, anchor),
                None => leave(list, std::slice::from_ref(source)),
            }
            applied = true;
        });
        match result {
            Ok(list) => self.hosts.skippers.groups.list = list,
            Err(e) => {
                self.error = Some(e.to_string());
                return false;
            }
        }
        if applied {
            self.hosts.skippers.groups.clear_picks();
        }
        if let Some(g) = from.filter(|g| g.host == self.hosts.shown) {
            self.leave_skipper_head(&g.id);
        }
        applied
    }

    /// The Host's rows in list order: its groups in their saved order,
    /// pinned groups first, then the rows in no group. A member with its own
    /// pin is also under its group's head.
    pub(super) fn skipper_blocks(&self, rows: Vec<Pin>) -> Vec<(Option<Group>, Vec<Pin>)> {
        let host = self.hosts.shown.clone();
        let mut groups: Vec<&Group> = self
            .hosts
            .skippers
            .groups
            .list
            .iter()
            .filter(|g| g.host == host)
            .collect();
        groups.sort_by_key(|g| !g.pinned);
        let mut out: Vec<(Option<Group>, Vec<Pin>)> = Vec::new();
        for g in &groups {
            let members = g
                .members
                .iter()
                .map(|(scope, _)| (host.clone(), scope.clone()))
                .collect();
            out.push((Some((*g).clone()), members));
        }
        for pin in rows {
            if !groups.iter().any(|g| g.has(&pin)) {
                out.push((None, vec![pin]));
            }
        }
        out
    }

    pub(super) fn skipper_group_head(
        &self,
        g: &Group,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let key = format!("{ROW}{}", g.id);
        self.note_row(&key);
        let focused = !self.hosts.background;
        let current = focused && self.current.as_deref() == Some(key.as_str());
        let waiting = g.members.iter().any(|(scope, _)| {
            self.pin_session(&(g.host.clone(), scope.clone()))
                .is_some_and(|i| self.screens[i].info.state == SessionState::Waiting)
        });
        let open = !g.collapsed;
        let (show, fold, menu, arm) = (g.id.clone(), g.id.clone(), g.id.clone(), g.id.clone());
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let groups = &self.hosts.skippers.groups;
        groups.heads.borrow_mut().push((g.id.clone(), bounds.clone()));
        let drag = groups
            .press
            .as_ref()
            .filter(|p| p.pointer.is_some() && !p.cancelled);
        let dragged = drag.is_some_and(|p| p.id == g.id);
        let mark = drag
            .and_then(|p| p.mark.as_ref())
            .filter(|(id, _)| *id == g.id)
            .map(|(_, after)| *after);
        let index = groups.list.iter().position(|group| group.id == g.id).unwrap_or_default();
        let row = div()
            .id(SharedString::from(format!("skg:{}", g.id)))
            .when(focused, |d| self.row_a11y(d, &key, g.name.clone(), Some(open)))
            .relative()
            .map(|d| self.group_row_style(d, crate::tree::EDGE, current, focused && self.ringed(&key)))
            .when(self.skipper_heading_target(&g.id), |d| d.bg(t.row_sel()))
            .when(dragged, |d| d.opacity(0.4))
            .child(
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .children(mark.map(|after| {
                let line = div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(rgb(t.text));
                if after { line.bottom_0() } else { line.top_0() }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, _| {
                    this.arm_group_head(&arm, e.position.y);
                }),
            );
        row.child(crate::tree::layout_glyph(&g.layout, t.group_ink_at(index), 14., 11.))
        .child(self.group_label(&Renaming::SkipperGroup(g.id.clone()), &g.name, current, window, cx))
        .when(waiting, |d| {
            d.child(
                svg()
                    .path(icons::path("bell"))
                    .size(px(12.))
                    .flex_none()
                    .text_color(rgb(t.waiting_text)),
            )
        })
        .child(
            self.group_disclosure(&g.name, open)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.hosts.skippers.groups.clear_picks();
                    this.current = Some(key.clone());
                    this.keys = Keys::Tree;
                    this.fold_skipper_group(&fold, None);
                    window.focus(&this.focus, cx);
                    cx.notify();
                })),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.cancel_skipper_drag();
                this.skipper_group_menu(&menu, e.position);
                cx.notify();
            }),
        )
        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
            this.hosts.skippers.groups.clear_picks();
            if e.click_count() >= 2 {
                this.start_rename(Renaming::SkipperGroup(show.clone()));
                return cx.notify();
            }
            this.show_skipper_group(&show);
            window.focus(&this.focus, cx);
            cx.notify();
        }))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Groups;

    #[test]
    fn cross_host_skipper_selection_keeps_the_pressed_rows() {
        let mac = Some("mac".to_owned());
        let deb = Some("thr0w-deb".to_owned());
        let order = [
            (mac.clone(), None),
            (mac, Some("skiff".to_owned())),
            (deb.clone(), None),
            (deb, Some("skiff".to_owned())),
        ];
        let mut groups = Groups::default();
        groups.pick(&order[3], Some(order[0].clone()), &order, false);
        assert_eq!(groups.picks, [order[0].clone(), order[3].clone()]);
        assert!(!groups.can_group());

        // Extend back across the Host boundary from the last Ctrl+click.
        groups.pick(&order[1], Some(order[3].clone()), &order, true);
        assert_eq!(groups.picks, order[1..]);
        assert!(!groups.can_group());
        groups.pick(&order[2], Some(order[1].clone()), &order, true);
        assert_eq!(groups.picks, order[2..]);
        assert!(groups.can_group());

        groups.clear_picks();
        groups.pick(&order[2], Some(order[0].clone()), &order, true);
        assert_eq!(groups.picks, order[..=2]);
        groups.pick(&order[2], Some(order[2].clone()), &order, false);
        assert_eq!(groups.picks, order[..2]);
        assert!(groups.can_group());
    }
}

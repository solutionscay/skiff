//! Ordered picks belong to one Host. Moving the cursor never opens a pane.
use crate::i18n;
use anyhow::{Result, ensure};
use gpui::{prelude::*, *};
use skiff_client::Client;
use skiff_core::{
    group::{Group, Layout, SplitDir, is_slot},
    session::{SessionInfo, SessionState},
};
use skiff_host_api::Capability;

use crate::{
    Keys, Workspace,
    daemon::{self, Command},
    ui::{Act, Confirm, Entry, item},
};

const MAX_PANES: usize = 4;

// Only real placeholders are empty. A missing screen may still be a live
// session on the Host, so it must never qualify a layout for deletion.
pub(crate) fn empty_layout(group: &Group) -> bool {
    group.layout.sessions().iter().all(|id| is_slot(id))
}

#[derive(Clone, Default)]
struct Picks {
    ids: Vec<String>,
    empty: Vec<Group>,
}

impl Picks {
    fn is_empty(&self) -> bool {
        self.ids.is_empty() && self.empty.is_empty()
    }

    fn add(&mut self, other: Picks) {
        for id in other.ids {
            if !self.ids.contains(&id) {
                self.ids.push(id);
            }
        }
        for group in other.empty {
            if !self.empty.iter().any(|g| g.id == group.id) {
                self.empty.push(group);
            }
        }
    }
}

#[derive(Default)]
pub struct Selection {
    picks: Picks,
    anchor: Option<String>,
    // Freeze both kinds of target at the start of a gesture.
    anchor_picks: Picks,
    base: Option<Picks>,
    /// The current project row anchors its keyboard menus.
    pub project_menu_at: std::rc::Rc<std::cell::Cell<Option<Point<Pixels>>>>,
    /// Top right of each visible worktree row, or its project row for a bare worktree.
    pub launch_at: std::rc::Rc<
        std::cell::RefCell<std::collections::HashMap<std::path::PathBuf, Point<Pixels>>>,
    >,
    pub(crate) reveal: std::cell::Cell<bool>,
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.picks.is_empty()
    }

    pub fn has_empty_groups(&self) -> bool {
        !self.picks.empty.is_empty()
    }

    pub fn action_key(&self) -> &'static str {
        action_key(self.has_empty_groups(), !self.picks.ids.is_empty())
    }

    pub fn session_ids(&self) -> &[String] {
        &self.picks.ids
    }

    pub fn contains(&self, id: &str) -> bool {
        self.picks.ids.iter().any(|s| s == id)
    }

    pub fn remove(&mut self, id: &str) {
        for picks in [&mut self.picks, &mut self.anchor_picks]
            .into_iter()
            .chain(&mut self.base)
        {
            picks.ids.retain(|s| s != id);
        }
        if self
            .anchor
            .as_deref()
            .and_then(|k| k.strip_prefix("session:"))
            == Some(id)
        {
            self.anchor = None;
        }
    }

    // Group updates also retire successful removals. Never turn a saved
    // empty layout into a pick of the sessions that later fill it.
    pub fn groups_changed(&mut self, groups: &[Group]) {
        for picks in [&mut self.picks, &mut self.anchor_picks]
            .into_iter()
            .chain(&mut self.base)
        {
            picks.empty.retain(|g| groups.contains(g));
        }
    }

    fn toggle(&mut self, key: &str, picks: Picks) {
        self.anchor = Some(key.to_owned());
        self.anchor_picks = picks.clone();
        self.base = None;
        if picks.ids.iter().all(|id| self.contains(id))
            && picks.empty.iter().all(|g| self.picks.empty.contains(g))
        {
            self.picks.ids.retain(|id| !picks.ids.contains(id));
            self.picks.empty.retain(|g| !picks.empty.contains(g));
        } else {
            self.picks.add(picks);
        }
        self.reveal.set(true);
    }

    fn extend(&mut self, anchor: &str, picks: Picks, keyboard: bool) {
        if !keyboard || self.anchor.as_deref() != Some(anchor) {
            self.base = None;
        }
        self.picks = self.base.get_or_insert_with(|| self.picks.clone()).clone();
        self.anchor = Some(anchor.to_owned());
        self.picks.add(picks);
        self.reveal.set(true);
    }
}

// Empty groups are leaf rows. A populated header contributes its hidden
// members only at an endpoint, never while crossing the header.
fn range_picks(rows: &[String], from: usize, to: usize, members: impl Fn(&str) -> Picks) -> Picks {
    let mut result = Picks::default();
    for i in from.min(to)..=from.max(to) {
        let picks = members(&rows[i]);
        if i == from || i == to || rows[i].starts_with("session:") || !picks.empty.is_empty() {
            result.add(picks);
        }
    }
    result
}

impl Workspace {
    // A range may grow past the viewport, including when the bar first
    // takes its two rows. Measure once so manual scrolling still works.
    pub fn selection_cursor(&self, row: Stateful<Div>, current: bool) -> Stateful<Div> {
        if !current || !self.tree_selection.reveal.replace(false) {
            return row;
        }
        let list = self.tree_scroll.clone();
        row.relative().child(
            canvas(
                move |bounds, window, _| {
                    window.on_next_frame(move |window, _| {
                        let view = list.bounds();
                        let mut offset = list.offset();
                        if bounds.origin.y < view.origin.y {
                            offset.y += view.origin.y - bounds.origin.y;
                        } else if bounds.bottom() > view.bottom() {
                            offset.y -= bounds.bottom() - view.bottom();
                        } else {
                            return;
                        }
                        list.set_offset(offset);
                        window.refresh();
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }

    fn members(&self, gid: &str) -> Vec<String> {
        self.connection
            .groups
            .iter()
            .find(|g| g.id == gid)
            .map(|g| {
                g.layout
                    .sessions()
                    .into_iter()
                    .filter(|id| !is_slot(id) && self.find(id).is_some())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn group_mark(&self, gid: &str) -> Option<bool> {
        if self.tree_selection.is_empty() {
            return None;
        }
        if self.tree_selection.picks.empty.iter().any(|g| g.id == gid) {
            return Some(true);
        }
        let members = self.members(gid);
        let picked = members
            .iter()
            .filter(|id| self.tree_selection.contains(id))
            .count();
        (picked > 0).then_some(picked == members.len())
    }

    fn row_picks(&self, key: &str) -> Picks {
        let mut picks = Picks::default();
        if let Some(id) = key.strip_prefix("session:")
            && !is_slot(id)
            && self.find(id).is_some()
        {
            picks.ids.push(id.to_owned());
        } else if let Some(gid) = key.strip_prefix("group:") {
            if let Some(group) = self
                .connection
                .groups
                .iter()
                .find(|g| g.id == gid && empty_layout(g))
            {
                picks.empty.push(group.clone());
            } else {
                picks.ids = self.members(gid);
            }
        }
        picks
    }

    pub fn pick_click(&mut self, key: String, m: Modifiers) -> bool {
        if m.shift {
            self.select_range(&key, None);
        } else if crate::keys::primary_gesture(m) {
            self.toggle_rows(key);
        } else {
            return false;
        }
        true
    }

    fn toggle_rows(&mut self, key: String) {
        let picks = self.row_picks(&key);
        if picks.is_empty() {
            return;
        }
        self.tree_selection.toggle(&key, picks);
        self.current = Some(key);
        self.keys = Keys::Tree;
    }

    fn visible_picks(&self) -> Vec<String> {
        let mut rows = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (route, key) in &self.hosts.navigation {
            if *route == self.hosts.generation
                && !self.row_picks(key).is_empty()
                && seen.insert(key)
            {
                rows.push(key.clone());
            }
        }
        rows
    }

    fn select_range(&mut self, key: &str, step: Option<isize>) {
        let rows = self.visible_picks();
        let index = |k: &str| rows.iter().position(|r| r == k);
        let Some(at) = index(key) else { return };
        let Some(to) = at
            .checked_add_signed(step.unwrap_or(0))
            .filter(|i| *i < rows.len())
        else {
            return;
        };
        // Opening a row can give the keys to a terminal or an empty slot.
        // The row still starts the first range if it is visible on this Host.
        let from = self
            .tree_selection
            .anchor
            .as_deref()
            .and_then(index)
            .or_else(|| self.current.as_deref().and_then(index))
            .or_else(|| {
                let id = self.active.as_deref().filter(|id| self.on_screen(id))?;
                index(&format!("session:{id}"))
            })
            .unwrap_or(at);
        if self.tree_selection.anchor.as_ref() != Some(&rows[from]) {
            self.tree_selection.anchor_picks = self.row_picks(&rows[from]);
        }
        let picks = range_picks(&rows, from, to, |k| {
            if k == rows[from] {
                let mut picks = self.row_picks(k);
                picks
                    .ids
                    .retain(|id| self.tree_selection.anchor_picks.ids.contains(id));
                picks
                    .empty
                    .retain(|g| self.tree_selection.anchor_picks.empty.contains(g));
                picks
            } else {
                self.row_picks(k)
            }
        });
        self.tree_selection
            .extend(&rows[from], picks, step.is_some());
        self.current = Some(rows[to].clone());
        self.keys = Keys::Tree;
    }

    pub fn selection_key(&mut self, key: &str, row: &str, shift: bool) -> bool {
        if self.skippers_view {
            return shift && self.skipper_selection_key(key, row);
        }
        if shift && key == "space" {
            self.toggle_rows(row.to_owned());
        } else if shift && matches!(key, "up" | "down") && !self.row_picks(row).is_empty() {
            self.select_range(row, Some(if key == "up" { -1 } else { 1 }));
        } else if key == "escape"
            && (self.tree_selection.anchor.is_some() || !self.tree_selection.is_empty())
        {
            self.tree_selection = Selection::default();
        } else if matches!(key, "delete" | "backspace") && !self.tree_selection.is_empty() {
            self.delete_selection();
        } else if !shift && key == "enter" && self.tree_selection.has_empty_groups() {
            // A mixed selection has no grouping operation.
            return true;
        } else if !shift && key == "enter" && self.tree_selection.session_ids().len() >= 2 {
            if let Some(batch) = self.selection_batch() {
                self.run_selection(Action::Group, batch);
            }
        } else {
            return false;
        }
        true
    }

    pub fn resume_session_row(&mut self) {
        if self.tree_selection.is_empty()
            && self
                .current
                .as_deref()
                .is_some_and(|k| k.starts_with("session:"))
            && let Some(id) = &self.active
        {
            self.current = Some(format!("session:{id}"));
        }
    }

    pub fn selection_cancel(&mut self) {
        if self.active_index().is_some() {
            self.keys = Keys::Terminal;
        }
        self.resume_session_row();
    }
}

#[derive(Clone, PartialEq)]
pub enum Action {
    Group,
    Ungroup,
    AskEnd,
    End,
}

// Activity can change between frames. A new process or a change to the set of
// running sessions invalidates an open menu or confirmation.
#[derive(Clone, PartialEq)]
struct Target {
    id: String,
    started: u64,
    pid: Option<u32>,
    state: SessionState,
    coordinator: bool,
    peek: bool,
    retiring: bool,
    scope: Option<String>,
}

impl Target {
    fn running(&self) -> bool {
        self.state != SessionState::Done
    }

    fn same_process(&self, session: &SessionInfo) -> bool {
        self.id == session.id && self.started == session.started_at && self.pid == session.pid
    }

    fn protected(&self) -> bool {
        self.peek || self.retiring || self.coordinator
    }

    fn disposition(&self) -> &'static str {
        i18n::tr(if self.protected() {
            "gpui.protected"
        } else if self.running() {
            "gpui.endLive"
        } else {
            "gpui.removeExited"
        })
    }

    fn of(s: &SessionInfo) -> Self {
        Self {
            id: s.id.clone(),
            started: s.started_at,
            pid: s.pid,
            state: s.state,
            coordinator: s.coordinator,
            peek: s.peek,
            retiring: s.retiring,
            scope: if s.coordinator {
                Some("grand".into())
            } else {
                s.skipper.clone()
            },
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Batch {
    route: u64,
    targets: Vec<Target>,
    groups: Vec<Group>,
    empty: Vec<Group>,
    // A row menu outside the selection acts only on that group.
    group_row: Option<String>,
    preview: Option<Preview>,
}

#[derive(Clone, PartialEq)]
struct Preview {
    summary: String,
    lines: Vec<String>,
    warnings: Vec<(String, String)>,
}

struct Plan {
    add: Option<Group>,
    panes: Vec<String>,
    focus: String,
    label: String,
    status: String,
}

fn action_key(empty_groups: bool, sessions: bool) -> &'static str {
    match (empty_groups, sessions) {
        (false, _) => "gpui.endSelected",
        (true, false) => "gpui.removeSelected",
        (true, true) => "gpui.endRemoveSelected",
    }
}

impl Batch {
    pub fn empty_only(&self) -> bool {
        self.targets.is_empty() && !self.empty.is_empty()
    }

    fn action_label(&self) -> &'static str {
        i18n::tr(action_key(!self.empty.is_empty(), !self.targets.is_empty()))
    }

    fn status(&self) -> String {
        if self.empty.is_empty() {
            return i18n::tn("menu.selected", self.targets.len(), &[]);
        }
        i18n::fill(
            i18n::tr("gpui.picks"),
            &[
                ("groups", &self.empty.len().to_string()),
                ("panes", &self.targets.len().to_string()),
            ],
        )
    }

    fn ids(&self) -> Vec<String> {
        self.targets.iter().map(|s| s.id.clone()).collect()
    }

    pub fn eligible(&self) -> bool {
        !self.empty.is_empty() || self.targets.iter().any(|t| !t.protected())
    }

    pub fn announcement(&self) -> String {
        let Some(preview) = &self.preview else {
            return String::new();
        };
        std::iter::once(&preview.summary)
            .chain(&preview.lines)
            .chain(preview.warnings.iter().map(|(_, text)| text))
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn counts(&self) -> (usize, usize, usize) {
        let mut live = 0;
        let mut exited = 0;
        let mut protected = 0;
        for target in &self.targets {
            if target.protected() {
                protected += 1;
            } else if target.running() {
                live += 1;
            } else {
                exited += 1;
            }
        }
        (live, exited, protected)
    }

    fn lone_skipper(&self, group: &Group) -> bool {
        matches!(&group.layout, Layout::Pane { session } if self.targets.iter().any(|s|
            s.id == *session && s.running() && !s.retiring && s.scope.is_some()))
    }

    fn grouped(&self) -> Vec<String> {
        self.ids()
            .into_iter()
            .filter(|id| {
                self.groups
                    .iter()
                    .any(|g| !self.lone_skipper(g) && g.layout.sessions().contains(id))
            })
            .collect()
    }

    fn plan(&self) -> Option<Plan> {
        if !self.empty.is_empty() {
            return None;
        }
        let panes = self.ids();
        let n = panes.len();
        let groups: Vec<_> = self
            .groups
            .iter()
            .filter(|g| !self.lone_skipper(g))
            .collect();
        if let [group] = groups.as_slice() {
            let mut all = group.layout.sessions();
            if all.iter().all(|id| is_slot(id) || panes.contains(id)) {
                let loose: Vec<_> = panes
                    .iter()
                    .filter(|id| !all.contains(id))
                    .cloned()
                    .collect();
                // A whole group already exists. Its row shows it.
                let focus = loose.first()?.clone();
                let count = loose.len();
                all.extend(loose);
                return Some(Plan {
                    add: Some((*group).clone()),
                    panes: all,
                    focus,
                    label: i18n::arg("select.addTo", "name", &group.name),
                    status: i18n::fill(
                        i18n::tr("select.addToStatus"),
                        &[
                            ("n", &n.to_string()),
                            ("count", &count.to_string()),
                            ("name", &(group.name).to_string()),
                        ],
                    ),
                });
            }
        }
        Some(Plan {
            add: None,
            focus: panes.first()?.clone(),
            panes,
            label: i18n::tr("select.newGroup").into(),
            status: if groups.is_empty() {
                i18n::arg("select.newGroupStatus", "n", &n)
            } else {
                i18n::arg("select.newGroupLeave", "n", &n)
            },
        })
    }
}

fn touched(groups: &[Group], targets: &[Target]) -> Vec<Group> {
    groups
        .iter()
        .filter(|g| {
            let members = g.layout.sessions();
            targets.iter().any(|s| members.contains(&s.id))
        })
        .cloned()
        .map(|mut g| {
            // Pane focus is local and does not change membership.
            g.focus = None;
            g
        })
        .collect()
}

impl Workspace {
    fn selection_batch(&self) -> Option<Batch> {
        let picks = &self.tree_selection.picks;
        self.batch_for(&picks.ids, &picks.empty)
    }

    pub(crate) fn queue_drop(
        &mut self,
        ids: &[String],
        group: Option<Group>,
        focus: Option<String>,
    ) {
        let Some(batch) = self.batch_for(ids, &[]) else {
            return;
        };
        self.tree_selection = Selection::default();
        self.send(Command::Selection(Box::new(Change {
            batch,
            pins: Default::default(),
            edit: Edit::Drop(group, focus),
            cursor: self.current.clone(),
        })));
    }

    fn batch_for(&self, ids: &[String], empty: &[Group]) -> Option<Batch> {
        if (ids.is_empty() && empty.is_empty()) || !empty_unchanged(empty, &self.connection.groups)
        {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let targets = ids
            .iter()
            .filter(|id| seen.insert(id.as_str()))
            .map(|id| self.find(id).map(|i| Target::of(&self.screens[i].info)))
            .collect::<Option<Vec<_>>>()?;
        let groups = touched(&self.connection.groups, &targets);
        Some(Batch {
            route: self.hosts.generation,
            targets,
            groups,
            empty: empty.to_vec(),
            preview: None,
            group_row: None,
        })
    }

    fn skipper_warnings(&self, targets: &[Target]) -> Vec<(String, String)> {
        let mut warnings = Vec::new();
        for scope in targets
            .iter()
            .filter(|t| t.running() && !t.protected())
            .filter_map(|t| t.scope.as_deref())
        {
            let name = if scope == "grand" {
                i18n::arg("endSkipper.agent", "name", &self.main_name)
            } else if let Some(fleet) = scope.strip_prefix("fleet:") {
                i18n::fill(
                    i18n::tr("endSkipper.fleet"),
                    &[
                        ("name", &fleet.to_string()),
                        ("word", &(self.skipper_word).to_string()),
                    ],
                )
            } else {
                i18n::fill(
                    i18n::tr("endSkipper.project"),
                    &[
                        ("name", &scope.to_string()),
                        ("word", &(self.skipper_word).to_string()),
                    ],
                )
            };
            let mut line = i18n::arg("endSkipper.line", "name", &name);
            let count = self.skipper_open_tasks(scope);
            if count > 0 {
                line.push_str(i18n::tr("sentence.join"));
                line.push_str(&i18n::tn("endSkipper.tasks", count as usize, &[]));
            }
            warnings.push((scope.to_owned(), line));
        }
        warnings
    }

    pub(crate) fn end_allowed(&self, batch: &Batch) -> bool {
        self.selection_allowed(Capability::session_groups())
            && (batch.empty_only() || self.selection_allowed(Capability::session_lifecycle()))
    }

    fn selection_allowed(&self, capability: Capability) -> bool {
        !self.hosts.down && self.connection.selection_allowed(self.remote(), capability)
    }

    pub fn multi_row(&self, id: &str) -> bool {
        self.tree_selection.session_ids().len() > 1 && self.tree_selection.contains(id)
    }

    pub fn selection_menu(&mut self, at: Point<Pixels>) {
        let Some(batch) = self.selection_batch() else {
            return;
        };
        let n = batch.targets.len();
        let grouped = batch.grouped().len();
        let mut entries = Vec::new();
        let can_group = self.selection_allowed(Capability::session_groups());
        let act = |a| Act::Selection(a, Box::new(batch.clone()));
        if n >= 2
            && let Some(plan) = batch.plan()
        {
            let label = if plan.add.is_some() {
                plan.label
            } else {
                i18n::tn("menu.groupSelected", n as usize, &[])
            };
            let mut entry = item("code-group", &label, None, act(Action::Group));
            entry.disabled = !can_group || plan.panes.len() > MAX_PANES;
            entries.push(Entry::Item(entry));
        }
        if grouped > 0 && batch.empty.is_empty() {
            let label = i18n::tn("menu.ungroupSelected", grouped as usize, &[]);
            let mut entry = item("code-ungroup", &label, None, act(Action::Ungroup));
            entry.disabled = !can_group;
            entries.push(Entry::Item(entry));
        }
        let mut end = item(
            if batch.empty_only() {
                "tools-trash-2"
            } else {
                "indicators-square-stop"
            },
            batch.action_label(),
            Some("k"),
            act(Action::AskEnd),
        );
        end.danger = true;
        end.disabled = !self.end_allowed(&batch);
        entries.push(Entry::Item(end));
        self.open_ctx(batch.status(), entries, at, self.project_color(None));
    }

    pub fn delete_selection(&mut self) {
        if let Some(batch) = self.selection_batch() {
            self.run_selection(Action::AskEnd, batch);
        }
    }

    pub(crate) fn group_batch(&self, gid: &str) -> Option<Batch> {
        let picks = self.row_picks(&format!("group:{gid}"));
        let mut batch = self.batch_for(&picks.ids, &picks.empty)?;
        batch.group_row = Some(gid.to_owned());
        Some(batch)
    }

    pub fn ask_end_group(&mut self, gid: &str) {
        if let Some(batch) = self.group_batch(gid) {
            self.run_selection(Action::AskEnd, batch);
        }
    }

    fn preview(&self, batch: &Batch) -> Preview {
        let visible = self.visible_picks();
        let mut hidden = 0;
        let mut lines = Vec::new();
        for group in &batch.empty {
            lines.push(i18n::arg("gpui.removeEmpty", "name", &group.name));
        }
        for group in &batch.groups {
            let full = self
                .members(&group.id)
                .iter()
                .all(|id| batch.targets.iter().any(|t| &t.id == id));
            lines.push(i18n::arg(
                if full {
                    "gpui.fullGroup"
                } else {
                    "gpui.partialGroup"
                },
                "name",
                &group.name,
            ));
        }
        for target in &batch.targets {
            let key = format!("session:{}", target.id);
            let mut parts = vec![
                self.session_label(self.find(&target.id).expect("batch from current screens")),
                target.id.clone(),
            ];
            for group in &batch.groups {
                if group.layout.sessions().contains(&target.id) {
                    parts.push(group.name.clone());
                }
            }
            if !visible.contains(&key) {
                hidden += 1;
                parts.push(i18n::tr("gpui.hiddenPane").into());
            }
            parts.push(target.disposition().into());
            lines.push(parts.join(" · "));
        }
        let (live, exited, protected) = batch.counts();
        let n = batch.targets.len();
        let mut summary = i18n::fill(
            i18n::tr("gpui.endTotals"),
            &[
                ("host", &self.shown_host_name()),
                ("panes", &n.to_string()),
                ("hidden", &hidden.to_string()),
                ("live", &live.to_string()),
                ("exited", &exited.to_string()),
                ("protected", &protected.to_string()),
            ],
        );
        if !batch.empty.is_empty() {
            summary.push('\n');
            summary.push_str(&i18n::arg("gpui.emptyTotal", "n", batch.empty.len()));
        }
        if live > 0 {
            summary.push('\n');
            summary.push_str(i18n::tr("gpui.unsavedWork"));
        }
        Preview {
            summary,
            lines,
            warnings: self.skipper_warnings(&batch.targets),
        }
    }

    pub fn run_selection(&mut self, action: Action, mut batch: Batch) {
        let current = match &batch.group_row {
            Some(gid) => self.group_batch(gid),
            None => self.selection_batch(),
        };
        let Some(mut now) = current else {
            self.error = Some(i18n::tr("gpui.selectionChanged").into());
            return;
        };
        if action == Action::End {
            now.preview = Some(self.preview(&now));
        }
        if now != batch {
            self.error = Some(i18n::tr("gpui.selectionChanged").into());
            return;
        }
        let edit = match action {
            Action::AskEnd | Action::End => {
                if !self.end_allowed(&batch) {
                    self.error = Some(i18n::tr("gpui.selectionChanged").into());
                    return;
                }
                if action == Action::AskEnd {
                    let preview = self.preview(&batch);
                    let body = preview.summary.clone();
                    batch.preview = Some(preview);
                    let (title, button) = if batch.empty_only() {
                        ("gpui.removeEmptyTitle", "gpui.removeExited")
                    } else if !batch.empty.is_empty() {
                        ("gpui.mixedTitle", "gpui.mixedAction")
                    } else {
                        ("gpui.endTitle", "endSessions.action")
                    };
                    self.confirm = Some(Confirm {
                        title: i18n::tr(title).into(),
                        body,
                        action: i18n::tr(button).into(),
                        act: Act::Selection(Action::End, Box::new(batch)),
                    });
                    return;
                }
                if !batch.eligible() {
                    return;
                }
                Edit::End
            }
            Action::Group | Action::Ungroup => {
                if !batch.empty.is_empty() || !self.selection_allowed(Capability::session_groups())
                {
                    return;
                }
                if action == Action::Group {
                    let Some(plan) = batch.plan() else { return };
                    if batch.targets.len() < 2 || plan.panes.len() > MAX_PANES {
                        return;
                    }
                    Edit::Group(plan)
                } else {
                    let pop = self.shown_group().and_then(|g| {
                        batch
                            .grouped()
                            .into_iter()
                            .find(|id| g.layout.sessions().contains(id))
                    });
                    Edit::Ungroup(pop)
                }
            }
        };
        self.tree_selection = Selection::default();
        if matches!(edit, Edit::End) {
            // SessionRemoved retires each successful pick. Errors keep their
            // original IDs without a late reply reselecting a different Host.
            self.tree_selection.picks = Picks {
                ids: batch
                    .targets
                    .iter()
                    .filter(|t| !t.protected())
                    .map(|t| t.id.clone())
                    .collect(),
                empty: batch.empty.clone(),
            };
        }
        self.send(Command::Selection(Box::new(Change {
            pins: self.close_pins(&batch.ids()),
            batch,
            edit,
            cursor: self.current.clone(),
        })));
    }
}

enum Edit {
    End,
    Group(Plan),
    Drop(Option<Group>, Option<String>),
    Ungroup(Option<String>),
}

pub struct Change {
    pins: crate::side::skippers::ClosePins,
    batch: Batch,
    edit: Edit,
    cursor: Option<String>,
}

fn build(ids: &[String]) -> Layout {
    if ids.len() == 1 {
        return Layout::Pane {
            session: ids[0].clone(),
        };
    }
    let (dir, at) = if ids.len() == 4 {
        (SplitDir::Col, 2)
    } else {
        (SplitDir::Row, 1)
    };
    Layout::Split {
        dir,
        ratio: 0.5,
        a: Box::new(build(&ids[..at])),
        b: Box::new(build(&ids[at..])),
    }
}

fn empty_leaf(layout: &mut Layout, id: &str) {
    match layout {
        Layout::Pane { session } if session == id => {
            *session = format!("slot:{}:{id}", skiff_core::session::now_ms())
        }
        Layout::Pane { .. } => {}
        Layout::Split { a, b, .. } => {
            empty_leaf(a, id);
            empty_leaf(b, id);
        }
    }
}

// A normal kill collapses a split. Vacate the exact leaves first, keeping
// existing empty slots, split ratios and all unselected sessions intact.
fn vacate(group: &Group, session: &SessionInfo) -> Group {
    let mut next = group.clone();
    empty_leaf(&mut next.layout, &session.id);
    if next.focus.as_ref() == Some(&session.id) {
        next.focus = next.layout.sessions().into_iter().find(|id| !is_slot(id));
    }
    if next.cwd.is_none() && next.layout.sessions().iter().all(|id| is_slot(id)) {
        next.cwd = Some(session.cwd.to_string_lossy().into_owned());
    }
    next
}

fn empty_unchanged(empty: &[Group], groups: &[Group]) -> bool {
    empty.iter().all(|g| empty_layout(g) && groups.contains(g))
}

fn unchanged(
    targets: &[Target],
    sessions: &[SessionInfo],
    expected: &[Group],
    groups: &[Group],
) -> bool {
    targets
        .iter()
        .all(|t| sessions.iter().any(|s| s.id == t.id && Target::of(s) == *t))
        && touched(groups, targets) == touched(expected, targets)
}

impl Change {
    async fn end(&self, client: &Client) -> Result<()> {
        let mut expected = self.batch.groups.clone();
        let mut failures = Vec::new();
        let mut remaining = self.batch.targets.clone();
        // Validate every pending removal and session before the first write.
        // Delete only snapshots picked as empty, never a layout just vacated
        // by ending its sessions. A group deletion cannot end a session.
        for (index, group) in self.batch.empty.iter().enumerate() {
            let sessions = if remaining.is_empty() {
                Vec::new()
            } else {
                client.list_sessions().await?
            };
            let groups = client.list_groups().await?;
            if !empty_unchanged(&self.batch.empty[index..], &groups)
                || !unchanged(&remaining, &sessions, &expected, &groups)
            {
                failures.push(i18n::tr("gpui.selectionChanged").into());
                anyhow::bail!("{}", failures.join("\n"));
            }
            if let Err(error) = client.delete_group(&group.id).await {
                failures.push(format!("{}: {error}", group.name));
            }
        }
        for target in &self.batch.targets {
            if target.protected() {
                continue;
            }
            let id = &target.id;
            let mut saved = Vec::new();
            let mut next = expected.clone();
            let mut stale = false;
            let result: Result<()> = async {
                let groups = client.list_groups().await?;
                let sessions = client.list_sessions().await?;
                // Validate the whole preview before the first write. Later
                // requests also check all remaining targets for arrivals.
                stale = !unchanged(&remaining, &sessions, &expected, &groups);
                ensure!(!stale, i18n::tr("gpui.selectionChanged"));
                let session = sessions.iter().find(|s| &s.id == id).unwrap();
                for group in groups.iter().filter(|g| g.layout.sessions().contains(id)) {
                    let updated = client.save_group(vacate(group, session)).await?;
                    if let Some(old) = next.iter_mut().find(|g| g.id == updated.id) {
                        *old = updated.clone();
                    }
                    saved.push((group.clone(), updated));
                }
                if !saved.is_empty() {
                    let groups = client.list_groups().await?;
                    let sessions = client.list_sessions().await?;
                    stale = !unchanged(&remaining, &sessions, &next, &groups)
                        || saved.iter().any(|(_, after)| !groups.contains(after));
                    ensure!(!stale, i18n::tr("gpui.selectionChanged"));
                }
                client.kill(id).await
            }
            .await;
            match result {
                Ok(()) => {
                    remaining.retain(|t| &t.id != id);
                    self.pins.closed(id);
                    expected = next;
                }
                Err(error) => {
                    failures.push(format!("{id}: {error}"));
                    // Never overwrite a concurrent edit or put a replacement
                    // process back into a failed target's pane.
                    for (before, after) in saved {
                        let restored: Result<()> = async {
                            ensure!(
                                client.list_groups().await?.contains(&after)
                                    && client
                                        .list_sessions()
                                        .await?
                                        .iter()
                                        .any(|s| target.same_process(s) && !s.peek),
                                i18n::tr("gpui.selectionChanged")
                            );
                            client.save_group(before).await?;
                            Ok(())
                        }
                        .await;
                        if let Err(e) = restored {
                            failures.push(format!("{id}: {e}"));
                            stale = true;
                        }
                    }
                    if stale {
                        break;
                    }
                }
            }
        }
        ensure!(failures.is_empty(), "{}", failures.join("\n"));
        Ok(())
    }
}

// Execute on the owning connection's serial command queue. The daemon assigns
// new group IDs. Only the reply for the saved group can open it.
impl Change {
    pub async fn apply(
        self,
        client: &Client,
        tx: &async_channel::Sender<daemon::Update>,
    ) -> Result<()> {
        if matches!(self.edit, Edit::End) {
            return self.end(client).await;
        }
        let sessions = client.list_sessions().await?;
        let mut selected = Vec::new();
        for target in &self.batch.targets {
            let s = sessions
                .iter()
                .find(|s| s.id == target.id && !s.peek && Target::of(s) == *target);
            selected.push(s.ok_or_else(|| anyhow::anyhow!(i18n::tr("gpui.sessionChanged")))?);
        }
        let groups = client.list_groups().await?;
        ensure!(
            touched(&groups, &self.batch.targets) == self.batch.groups,
            i18n::tr("gpui.groupChanged")
        );
        let dropped = matches!(self.edit, Edit::Drop(..));
        let (keep, focus) = match self.edit {
            Edit::Drop(Some(group), focus) => {
                if !group.id.is_empty() && !self.batch.groups.iter().any(|g| g.id == group.id) {
                    // An all-slot group has no session in the batch.
                    let old = groups.iter().find(|g| g.id == group.id);
                    ensure!(
                        old.is_some_and(|g| g.layout.sessions().iter().all(|s| is_slot(s))),
                        i18n::tr("gpui.groupChanged")
                    );
                }
                (Some(client.save_group(group).await?.id), focus)
            }
            Edit::Drop(None, focus) => (None, focus),
            Edit::End => unreachable!(),
            Edit::Ungroup(pop) => (None, pop),
            Edit::Group(plan) => {
                let layout = build(&plan.panes);
                let mut group = if let Some(mut group) = plan.add {
                    group.layout = layout;
                    group
                } else {
                    let mut name = selected
                        .iter()
                        .take(3)
                        .map(|s| Workspace::agent_name(s))
                        .collect::<Vec<_>>()
                        .join(" + ");
                    if selected.len() > 3 {
                        name.push_str(" +1");
                    }
                    Group {
                        id: String::new(),
                        name,
                        focus: None,
                        cwd: None,
                        layout,
                    }
                };
                group.focus = Some(plan.focus.clone());
                let saved = client.save_group(group).await?;
                (Some(saved.id), Some(plan.focus))
            }
        };
        // Save each affected group once. Removing its last member leaves a
        // slot in that worktree, including any other empty panes.
        for mut group in groups {
            if keep.as_ref() == Some(&group.id)
                || !self.batch.groups.iter().any(|g| g.id == group.id)
            {
                continue;
            }
            if self.batch.lone_skipper(&group) {
                if keep.is_some() {
                    client.delete_group(&group.id).await?;
                }
                continue;
            }
            for s in &selected {
                if !group.layout.sessions().contains(&s.id) {
                    continue;
                }
                let rest = group.layout.without(&s.id);
                if let Some(rest) = rest.filter(|l| l.sessions().iter().any(|id| !is_slot(id))) {
                    group.layout = rest;
                } else {
                    if group.cwd.is_none() {
                        group.cwd = Some(s.cwd.to_string_lossy().into_owned());
                    }
                    empty_leaf(&mut group.layout, &s.id);
                }
                if group.focus.as_ref() == Some(&s.id) {
                    group.focus = group.layout.sessions().into_iter().find(|id| !is_slot(id));
                }
            }
            client.save_group(group).await?;
        }
        let _ = tx
            .send(daemon::Update::Groups(client.list_groups().await?))
            .await;
        if let Some(id) = focus {
            let update = if dropped {
                daemon::Update::DropFocus(keep, id, self.cursor)
            } else {
                daemon::Update::SelectionFocus(keep, id, self.cursor)
            };
            let _ = tx.send(update).await;
        }
        Ok(())
    }
}

impl Workspace {
    pub fn selection_focus(&mut self, group: Option<String>, id: String, cursor: Option<String>) {
        if self.current != cursor || self.find(&id).is_none() || !self.tree_selection.is_empty() {
            return;
        }
        if let Some(gid) = &group
            && !self.members(gid).contains(&id)
        {
            return;
        }
        self.group = group;
        self.select(&id);
        self.current = Some(format!("session:{id}"));
        self.keys = Keys::Terminal;
    }

    pub fn selection_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let batch = self.selection_batch()?;
        let n = batch.targets.len();
        let plan = batch.plan().filter(|p| {
            n >= 2
                && p.panes.len() <= MAX_PANES
                && self.selection_allowed(Capability::session_groups())
        });
        let (action, label, status, ready) = match plan {
            Some(plan) => (Action::Group, plan.label, plan.status, true),
            None => (
                Action::AskEnd,
                batch.action_label().to_owned(),
                batch.status(),
                self.end_allowed(&batch),
            ),
        };
        let tip = label.clone();
        let t = self.tokens;
        let route = batch.route;
        let open = self
            .main_btn("sel-open")
            .when(action == Action::AskEnd, |b| {
                b.bg(t.btn_fill())
                    .text_color(rgb(t.error))
                    .hover(move |s| s.bg(t.hover()))
            })
            .accessibility_label(label.clone())
            .disabled(!ready)
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(10.))
            .child(div().truncate().child(label))
            .when(!ready, |b| b.opacity(0.45).cursor_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_selection(action.clone(), batch.clone());
                window.focus(&this.focus, cx);
                cx.notify();
            }));
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .bg(rgb(t.bg_raised))
                .border_t_1()
                .border_color(rgb(t.rule_strong))
                .child(
                    div()
                        .h(px(40.))
                        .flex()
                        .items_center()
                        .px(px(16.))
                        .text_size(px(12.))
                        .text_color(rgb(if ready { t.text } else { t.text_2 }))
                        .border_b_1()
                        .border_color(rgb(t.rule))
                        .child(div().truncate().child(status)),
                )
                .child(
                    div()
                        .h(px(40.))
                        .flex()
                        .items_center()
                        .child(self.tip(open, tip))
                        .child(
                            gpui::base::Button::new("sel-clear")
                                .focusable(false)
                                .accessibility_label(i18n::tr("select.clear"))
                                .w(px(96.))
                                .flex_none()
                                .h_full()
                                .cursor_pointer()
                                .group("sel-clear")
                                .px(px(2.))
                                .child(
                                    div()
                                        .id("fill")
                                        .flex_1()
                                        .h(px(28.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .group_hover("sel-clear", |s| s.bg(t.btn_fill()))
                                        .group_active("sel-clear", |s| {
                                            s.bg(crate::tree::rgba_of(t.text, 0.14))
                                        })
                                        .child(i18n::tr("select.clear")),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if route != this.hosts.generation {
                                        return;
                                    }
                                    this.tree_selection = Selection::default();
                                    this.selection_cancel();
                                    window.focus(&this.focus, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    pub fn selection_warnings(&self, batch: &Batch) -> Vec<AnyElement> {
        let Some(preview) = &batch.preview else {
            return Vec::new();
        };
        let details = preview
            .lines
            .iter()
            .map(|line| div().child(line.clone()).into_any_element());
        details
            .chain(preview.warnings.iter().map(|(scope, line)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py(px(4.))
                    .child(self.face((scope != "grand").then_some(scope.as_str()), 20.))
                    .child(div().flex_1().min_w_0().child(line.clone()))
                    .into_any_element()
            }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Batch, Picks, Selection, Target, build, empty_unchanged, range_picks, touched, unchanged,
        vacate,
    };
    use skiff_core::{
        group::{Group, is_slot},
        session::{SessionInfo, SessionState},
    };

    fn session(id: &str) -> SessionInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "label": id, "role": "shell", "cwd": "/project", "command": "sh",
            "args": [], "state": "idle", "cols": 80, "rows": 24, "started_at": 42
        }))
        .unwrap()
    }

    #[test]
    fn crossing_a_folded_group_never_selects_its_siblings() {
        let rows = [
            "session:a",
            "group:g",
            "session:b",
            "group:folded",
            "session:c",
        ]
        .map(String::from);
        let members = |key: &str| Picks {
            ids: match key {
                "group:g" => vec!["b".into(), "sibling".into()],
                "group:folded" => vec!["hidden".into()],
                _ => vec![key.strip_prefix("session:").unwrap().to_owned()],
            },
            empty: Vec::new(),
        };
        let mut picks = Selection::default();
        picks.toggle("session:other", members("session:other"));
        picks.toggle(&rows[0], members(&rows[0]));
        assert_eq!(picks.session_ids(), ["other", "a"]);
        for (end, expected) in [
            (1, vec!["other", "a", "b", "sibling"]),
            (2, vec!["other", "a", "b"]),
            (3, vec!["other", "a", "b", "hidden"]),
            (4, vec!["other", "a", "b", "c"]),
            (2, vec!["other", "a", "b"]),
            (0, vec!["other", "a"]),
        ] {
            picks.extend(&rows[0], range_picks(&rows, 0, end, members), true);
            assert_eq!(picks.session_ids(), expected);
        }
        picks.toggle(&rows[1], members(&rows[1]));
        picks.toggle(&rows[2], members(&rows[2]));
        assert_eq!(picks.session_ids(), ["other", "a", "sibling"]);
        picks.remove("a");
        assert_eq!(picks.session_ids(), ["other", "sibling"]);
    }

    #[test]
    fn empty_layouts_are_not_sessions_and_an_arrival_invalidates_the_pick() {
        let empty = Group {
            id: "layout".into(),
            name: "Pair".into(),
            cwd: None,
            focus: None,
            layout: build(&["slot:left".into(), "slot:right".into()]),
        };
        let rows = ["session:a", "group:layout", "session:b"].map(String::from);
        let row = |key: &str| match key.strip_prefix("session:") {
            Some(id) => Picks {
                ids: vec![id.into()],
                ..Picks::default()
            },
            None => Picks {
                empty: vec![empty.clone()],
                ..Picks::default()
            },
        };
        let mut selection = Selection::default();
        selection.toggle(&rows[1], row(&rows[1]));
        assert!(!selection.is_empty() && selection.session_ids().is_empty());
        selection.toggle(&rows[1], row(&rows[1]));
        assert!(selection.is_empty());
        selection.extend(&rows[0], range_picks(&rows, 0, 2, row), true);
        assert_eq!(selection.session_ids(), ["a", "b"]);
        assert_eq!(selection.picks.empty.len(), 1);
        selection.extend(&rows[0], range_picks(&rows, 0, 0, row), true);
        assert!(!selection.has_empty_groups());
        selection.toggle(&rows[1], row(&rows[1]));
        let snapshot = selection.picks.empty.clone();
        assert!(empty_unchanged(&snapshot, std::slice::from_ref(&empty)));
        let mut filled = empty;
        filled.layout = build(&["arrival".into(), "slot:right".into()]);
        assert!(!empty_unchanged(&snapshot, std::slice::from_ref(&filled)));
        selection.groups_changed(&[filled]);
        assert_eq!(selection.session_ids(), ["a"]);
        assert!(!selection.has_empty_groups());
    }

    #[test]
    fn stale_process_membership_or_protection_blocks_the_batch() {
        let mut sessions = [session("a"), session("b")];
        let targets = sessions.each_ref().map(Target::of);
        let group = Group {
            id: "g".into(),
            name: "group".into(),
            cwd: None,
            focus: None,
            layout: build(&["a".into(), "slot:old".into()]),
        };
        let mut groups = [group.clone()];
        let expected = touched(&groups, &targets);
        assert!(unchanged(&targets, &sessions, &expected, &groups));
        groups[0].layout = build(&["a".into(), "arrival".into()]);
        assert!(!unchanged(&targets, &sessions, &expected, &groups));
        groups[0] = vacate(&group, &sessions[0]);
        let slots = groups[0].layout.sessions();
        assert!(is_slot(&slots[0]));
        assert_eq!(slots[1], "slot:old");
        assert_eq!(groups[0].cwd.as_deref(), Some("/project"));
        groups[0] = group;
        sessions[1].started_at += 1;
        assert!(!unchanged(&targets, &sessions, &expected, &groups));
        sessions[1] = session("b");
        sessions[1].state = SessionState::Done;
        assert!(!unchanged(&targets, &sessions, &expected, &groups));
        let mut batch = Batch {
            targets: sessions.iter().map(Target::of).collect(),
            route: 2,
            groups: expected.clone(),
            empty: Vec::new(),
            group_row: None,
            preview: None,
        };
        assert_eq!(batch.counts(), (1, 1, 0));
        batch.targets[0].retiring = true;
        assert_eq!(batch.counts(), (0, 1, 1));
        assert!(batch.eligible());
        batch.targets[1].coordinator = true;
        assert!(!batch.eligible());
        let mut other_host = batch.clone();
        other_host.route += 1;
        assert!(batch != other_host);
        sessions[1] = session("b");
        sessions[1].coordinator = true;
        assert!(Target::of(&sessions[1]).protected());
        assert!(!unchanged(&targets, &sessions, &expected, &groups));
    }
}

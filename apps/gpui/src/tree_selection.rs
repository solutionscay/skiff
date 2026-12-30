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

#[derive(Default)]
pub struct Selection {
    pub(crate) ids: Vec<String>,
    anchor: Option<String>,
    /// The current project row anchors its keyboard menus.
    pub project_menu_at: std::rc::Rc<std::cell::Cell<Option<Point<Pixels>>>>,
    /// Top right of each visible worktree row, or its project row for a bare worktree.
    pub launch_at: std::rc::Rc<
        std::cell::RefCell<std::collections::HashMap<std::path::PathBuf, Point<Pixels>>>,
    >,
    pub(crate) reveal: std::cell::Cell<bool>,
}

impl Selection {
    pub fn contains(&self, id: &str) -> bool {
        self.ids.iter().any(|s| s == id)
    }

    pub fn remove(&mut self, id: &str) {
        self.ids.retain(|s| s != id);
        if self.anchor.as_deref() == Some(id) {
            self.anchor = None;
        }
    }

    fn add(&mut self, ids: Vec<String>) {
        for id in ids {
            if !self.ids.contains(&id) {
                self.ids.push(id);
            }
        }
    }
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

    fn session_order(&self) -> Vec<String> {
        let mut order: Vec<String> = Vec::new();
        for (route, key) in &self.hosts.navigation {
            if *route == self.hosts.generation
                && let Some(id) = key.strip_prefix("session:")
                && self.find(id).is_some()
                && !order.iter().any(|s| s == id)
            {
                order.push(id.to_owned());
            }
        }
        order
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
                    .filter(|id| self.find(id).is_some())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn toggle_rows(&mut self, key: String) {
        let ids = if let Some(id) = key.strip_prefix("session:") {
            if self.find(id).is_none() {
                return;
            }
            self.tree_selection.reveal.set(true);
            self.tree_selection.anchor = Some(id.to_owned());
            vec![id.to_owned()]
        } else if let Some(gid) = key.strip_prefix("group:") {
            self.members(gid)
        } else {
            return;
        };
        if self.tree_selection.ids.is_empty() {
            let mut seed = match self
                .current
                .as_deref()
                .and_then(|k| k.strip_prefix("group:"))
            {
                Some(gid) if self.group.as_deref() == Some(gid) => self.members(gid),
                _ => self
                    .active
                    .iter()
                    .filter(|id| self.find(id).is_some())
                    .cloned()
                    .collect(),
            };
            seed.retain(|id| !ids.contains(id));
            self.tree_selection.add(seed);
        }
        if ids.iter().all(|id| self.tree_selection.contains(id)) {
            self.tree_selection.ids.retain(|id| !ids.contains(id));
        } else {
            self.tree_selection.add(ids);
        }
        self.current = Some(key);
        self.keys = Keys::Tree;
    }

    // A click adds the range. A key replaces it, so reversing direction shrinks it.
    pub fn select_range(&mut self, id: &str, step: Option<isize>) {
        let order = self.session_order();
        let index = |id: &str| order.iter().position(|s| s == id);
        let Some(at) = index(id) else { return };
        let Some(to) = at
            .checked_add_signed(step.unwrap_or(0))
            .filter(|i| *i < order.len())
        else {
            return;
        };
        let from = self
            .tree_selection
            .anchor
            .as_deref()
            .and_then(index)
            .or_else(|| {
                if step.is_none() {
                    self.active.as_deref().and_then(index)
                } else {
                    None
                }
            })
            .unwrap_or(at);
        if step.is_some() {
            self.tree_selection.ids.clear();
        }
        self.tree_selection.anchor = Some(order[from].clone());
        self.tree_selection
            .add(order[from.min(to)..=from.max(to)].to_vec());
        self.tree_selection.reveal.set(true);
        self.current = Some(format!("session:{}", order[to]));
        self.keys = Keys::Tree;
    }

    pub fn selection_key(&mut self, key: &str, row: &str, shift: bool) -> bool {
        if shift
            && matches!(key, "up" | "down")
            && let Some(id) = row.strip_prefix("session:")
        {
            self.select_range(id, Some(if key == "up" { -1 } else { 1 }));
        } else if key == "escape" && !self.tree_selection.ids.is_empty() {
            self.tree_selection = Selection::default();
        } else if key == "enter" && self.tree_selection.ids.len() >= 2 {
            if let Some(batch) = self.selection_batch() {
                self.run_selection(Action::Group, batch);
            }
        } else {
            return false;
        }
        true
    }

    pub fn resume_session_row(&mut self) {
        if self.tree_selection.ids.is_empty()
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
    running: bool,
    retiring: bool,
    scope: Option<String>,
}

impl Target {
    fn of(s: &SessionInfo) -> Self {
        Self {
            id: s.id.clone(),
            started: s.started_at,
            pid: s.pid,
            running: s.state != SessionState::Done,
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
    warnings: Vec<(String, String)>,
}

struct Plan {
    add: Option<Group>,
    panes: Vec<String>,
    focus: String,
    label: String,
    status: String,
}

impl Batch {
    fn ids(&self) -> Vec<String> {
        self.targets.iter().map(|s| s.id.clone()).collect()
    }

    fn running(&self) -> usize {
        self.targets.iter().filter(|t| t.running).count()
    }

    fn lone_skipper(&self, group: &Group) -> bool {
        matches!(&group.layout, Layout::Pane { session } if self.targets.iter().any(|s|
            s.id == *session && s.running && !s.retiring && s.scope.is_some()))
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
                    status: i18n::fill(i18n::tr("select.addToStatus"), &[("n", &n.to_string()), ("count", &count.to_string()), ("name", &(group.name).to_string())]),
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
        self.batch_for(&self.tree_selection.ids)
    }

    pub(crate) fn queue_drop(&mut self, ids: &[String], group: Option<Group>, focus: Option<String>) {
        let Some(batch) = self.batch_for(ids) else { return };
        self.tree_selection = Selection::default();
        self.send(Command::Selection(Box::new(Change {
            batch,
            pins: Default::default(),
            edit: Edit::Drop(group, focus),
            cursor: self.current.clone(),
        })));
    }

    fn batch_for(&self, ids: &[String]) -> Option<Batch> {
        if ids.is_empty() {
            return None;
        }
        let targets = ids
            .iter()
            .map(|id| self.find(id).map(|i| Target::of(&self.screens[i].info)))
            .collect::<Option<Vec<_>>>()?;
        let groups = touched(&self.connection.groups, &targets);
        Some(Batch {
            route: self.hosts.generation,
            targets,
            groups,
            warnings: Vec::new(),
        })
    }

    fn skipper_warnings(&self, targets: &[Target]) -> Vec<(String, String)> {
        let mut warnings = Vec::new();
        for scope in targets
            .iter()
            .filter(|t| t.running)
            .filter_map(|t| t.scope.as_deref())
        {
            let name = if scope == "grand" {
                i18n::arg("endSkipper.agent", "name", &self.main_name)
            } else if let Some(fleet) = scope.strip_prefix("fleet:") {
                i18n::fill(i18n::tr("endSkipper.fleet"), &[("name", &fleet.to_string()), ("word", &(self.skipper_word).to_string())])
            } else {
                i18n::fill(i18n::tr("endSkipper.project"), &[("name", &scope.to_string()), ("word", &(self.skipper_word).to_string())])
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

    fn selection_allowed(&self, capability: Capability) -> bool {
        !self.hosts.down && self.connection.selection_allowed(self.remote(), capability)
    }

    pub fn multi_row(&self, id: &str) -> bool {
        self.tree_selection.ids.len() > 1 && self.tree_selection.contains(id)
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
        if let Some(plan) = batch.plan() {
            let label = if plan.add.is_some() {
                plan.label
            } else {
                i18n::tn("menu.groupSelected", n as usize, &[])
            };
            let mut entry = item("code-group", &label, None, act(Action::Group));
            entry.disabled = !can_group || plan.panes.len() > MAX_PANES;
            entries.push(Entry::Item(entry));
        }
        if grouped > 0 {
            let label = i18n::tn("menu.ungroupSelected", grouped as usize, &[]);
            let mut entry = item("code-ungroup", &label, None, act(Action::Ungroup));
            entry.disabled = !can_group;
            entries.push(Entry::Item(entry));
        }
        let (icon, label) = if batch.running() == 0 {
            ("tools-trash-2", i18n::tn("menu.removeSelected", n as usize, &[]))
        } else {
            ("indicators-square-stop", i18n::tn("menu.endSelected", n as usize, &[]))
        };
        let mut end = item(icon, &label, None, act(Action::AskEnd));
        end.danger = true;
        end.disabled = !self.selection_allowed(Capability::session_lifecycle());
        entries.push(Entry::Item(end));
        self.open_ctx(
            i18n::tn("menu.selected", n as usize, &[]),
            entries,
            at,
            self.project_color(None),
        );
    }

    pub fn delete_selection(&mut self) {
        if let Some(batch) = self.selection_batch() {
            self.run_selection(Action::AskEnd, batch);
        }
    }

    pub fn run_selection(&mut self, action: Action, mut batch: Batch) {
        let Some(mut now) = self.selection_batch() else {
            return;
        };
        if action == Action::End {
            now.warnings = self.skipper_warnings(&now.targets);
        }
        if now != batch {
            return;
        }
        let n = batch.targets.len();
        if n < 2 {
            return;
        }
        let edit = match action {
            Action::AskEnd | Action::End => {
                if !self.selection_allowed(Capability::session_lifecycle()) {
                    return;
                }
                let running = batch.running();
                if running > 0 && action == Action::AskEnd {
                    batch.warnings = self.skipper_warnings(&batch.targets);
                    self.confirm = Some(Confirm {
                        title: i18n::tn("endSessions.title", n as usize, &[]),
                        body: i18n::tn("endSessions.body", running, &[]),
                        action: i18n::tr("endSessions.action").into(),
                        act: Act::Selection(Action::End, Box::new(batch)),
                    });
                    return;
                }
                Edit::End
            }
            Action::Group | Action::Ungroup => {
                if !self.selection_allowed(Capability::session_groups()) {
                    return;
                }
                if action == Action::Group {
                    let Some(plan) = batch.plan() else { return };
                    if plan.panes.len() > MAX_PANES {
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

// Execute on the owning connection's serial command queue. The daemon assigns
// new group IDs. Only the reply for the saved group can open it.
impl Change {
    pub async fn apply(
        self,
        client: &Client,
        tx: &async_channel::Sender<daemon::Update>,
    ) -> Result<()> {
        let sessions = client.list_sessions().await?;
        let ids = self.batch.ids();
        let mut selected = Vec::new();
        for target in &self.batch.targets {
            let s = sessions
                .iter()
                .find(|s| s.id == target.id && !s.peek && Target::of(s) == *target);
            selected.push(s.ok_or_else(|| anyhow::anyhow!(i18n::tr("gpui.sessionChanged")))?);
        }
        if matches!(self.edit, Edit::End) {
            return daemon::end_sessions(client, ids, self.pins).await;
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
                    ensure!(old.is_some_and(|g| g.layout.sessions().iter().all(|s| is_slot(s))),
                        i18n::tr("gpui.groupChanged"));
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
        if self.current != cursor || self.find(&id).is_none() || !self.tree_selection.ids.is_empty()
        {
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
        let plan = batch.plan()?;
        let n = batch.targets.len();
        let excess = plan.panes.len().saturating_sub(MAX_PANES);
        let ready = n >= 2 && excess == 0 && self.selection_allowed(Capability::session_groups());
        let (status, tip) = if excess > 0 {
            (
                i18n::fill(i18n::tr("select.tooMany"), &[("n", &n.to_string()), ("max", &MAX_PANES.to_string()), ("count", &excess.to_string())]),
                i18n::fill(i18n::tr("select.tooManyTitle"), &[("max", &MAX_PANES.to_string()), ("count", &excess.to_string())]),
            )
        } else if n == 1 {
            (
                i18n::tr("select.one").into(),
                i18n::tr("select.tooFew").into(),
            )
        } else {
            (plan.status, plan.label.clone())
        };
        let t = self.tokens;
        let route = batch.route;
        let open = self.main_btn("sel-open")
            .accessibility_label(plan.label.clone())
            .disabled(!ready)
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(10.))
            .child(div().truncate().child(plan.label))
            .when(!ready, |b| b.opacity(0.45).cursor_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_selection(Action::Group, batch.clone());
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
                        .when(excess > 0, |d| {
                            d.bg(rgb(t.waiting_bg))
                                .text_color(rgb(t.waiting_text))
                                .border_color(rgb(t.waiting))
                        })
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
                                        .group_active("sel-clear", |s| s.bg(crate::tree::rgba_of(t.text, 0.14)))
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
        batch
            .warnings
            .iter()
            .map(|(scope, line)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py(px(4.))
                    .child(self.face((scope != "grand").then_some(scope.as_str()), 20.))
                    .child(div().flex_1().min_w_0().child(line.clone()))
                    .into_any_element()
            })
            .collect()
    }
}

//! The side panel's tree, as `workspace/tree.ts` and the tree styles draw it:
//! section heads, project rows, worktree rows, groups and sessions. Sizes
//! follow `styles/tree*.css` and `styles/loudness.css` at normal zoom.

use crate::i18n;
use gpui::{prelude::*, *};
use skiff_core::{
    group::Layout,
    project::{Project, ProjectKind, Worktree},
    session::{SessionInfo, SessionState},
};

use std::collections::HashMap;

use crate::{Keys, Place, Workspace, icons, side::Crew};

/// Child rows (worktree, group, session) are 26px; project rows 40px.
const ROW: f32 = 26.;
const PROJECT_ROW: f32 = 40.;
/// The tree's indent grid: a project's badge at 12, its name and loose
/// sessions at 40, a worktree's sessions at 62.
pub(crate) const EDGE: f32 = 12.;
const IN_PROJECT: f32 = 40.;
const IN_WORKTREE: f32 = 62.;
const NESTED: f32 = 22.;
pub fn rgba_of(c: u32, a: f32) -> Hsla {
    let mut h: Hsla = rgb(c).into();
    h.a = a;
    h
}

/// A worktree that needs no row of its own: the only one, on its usual branch.
pub fn bare_worktree(p: &Project) -> bool {
    if p.worktrees.len() != 1 {
        return false;
    }
    let w = &p.worktrees[0];
    if p.kind == ProjectKind::Folder {
        return true;
    }
    let usual = match &p.default_branch {
        Some(d) => w.branch.as_ref() == Some(d),
        None => matches!(w.branch.as_deref(), Some("main" | "master")),
    };
    w.is_main && usual && !w.locked && !w.prunable
}

struct GroupRows {
    index: usize,
    members: Vec<usize>,
}

#[derive(Default)]
struct Children {
    groups: Vec<GroupRows>,
    sessions: Vec<usize>,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    waiting: usize,
    working: usize,
    unread: usize,
}

impl Counts {
    fn add(&mut self, s: &SessionInfo) {
        match s.state {
            SessionState::Waiting => self.waiting += 1,
            SessionState::Working => self.working += 1,
            SessionState::Idle if s.unread => self.unread += 1,
            _ => {}
        }
    }
}

/// Built once for the current Host. Only occupied worktrees need a bucket.
#[derive(Default)]
struct TreePlacement<'a> {
    worktrees: HashMap<(usize, usize), Children>,
    other: Children,
    outside: Vec<(usize, &'a str)>,
    skippers: HashMap<&'a str, usize>,
    counts: HashMap<usize, Counts>,
}

impl TreePlacement<'_> {
    fn children(&mut self, place: Option<Place>) -> &mut Children {
        match place {
            Some(p) => self.worktrees.entry((p.project, p.worktree)).or_default(),
            None => &mut self.other,
        }
    }
}

fn visit_panes(layout: &Layout, visit: &mut impl FnMut(&str)) {
    match layout {
        Layout::Pane { session } => visit(session),
        Layout::Split { a, b, .. } => {
            visit_panes(a, visit);
            visit_panes(b, visit);
        }
    }
}

impl Workspace {
    fn tree_placement(&self, admiral_row: bool) -> TreePlacement<'_> {
        let mut tree = TreePlacement::default();
        let mut ids = HashMap::new();
        let mut places = Vec::with_capacity(self.screens.len());
        for (i, screen) in self.screens.iter().enumerate() {
            let s = &screen.info;
            if !self.connection.groups.is_empty() {
                ids.entry(s.id.as_str()).or_insert((i, false));
            }
            if let Some(scope) = Self::skipper_scope(s) {
                tree.skippers.entry(scope).or_insert(i);
            }
            let place = self.session_place(s);
            if let Some(p) = place {
                tree.counts.entry(p.project).or_default().add(s);
            }
            places.push(place);
        }

        for (index, g) in self.connection.groups.iter().enumerate() {
            let mut members = Vec::new();
            let mut slot = false;
            visit_panes(&g.layout, &mut |id| {
                if let Some((i, grouped)) = ids.get_mut(id) {
                    *grouped = true;
                    members.push(*i);
                } else if skiff_core::group::is_slot(id) {
                    slot = true;
                }
            });
            if members.is_empty() && !slot {
                continue;
            }
            let place = self.group_place_with(g, || members.iter().find_map(|&i| places[i]));
            tree.children(place).groups.push(GroupRows { index, members });
        }

        for (i, place) in places.into_iter().enumerate() {
            let s = &self.screens[i].info;
            let own = self.has_own_row(s);
            // Crew use their scope. Ordinary sessions use their worktree, even in groups.
            let outside = if own {
                self.outside_workspace(s)
            } else {
                place.and_then(|p| {
                    let project = &self.projects[p.project];
                    (!self.shows(project)).then_some(project.name.as_str())
                })
            };
            if let Some(name) = outside {
                tree.outside.push((i, name));
            }
            if ids.get(s.id.as_str()).is_some_and(|&(_, grouped)| grouped) {
                continue;
            }
            if !own || (place.is_none() && !admiral_row && s.coordinator) {
                tree.children(place).sessions.push(i);
            }
        }
        for children in tree.worktrees.values_mut().chain([&mut tree.other]) {
            if children.sessions.len() > 1 {
                self.by_start(&mut children.sessions);
            }
        }
        tree
    }

    /// The row with the keys shows a line above and below it, after keyboard use.
    pub fn ringed(&self, key: &str) -> bool {
        self.kbd && self.keys == Keys::Tree && self.current.as_deref() == Some(key)
    }

    /// The session's pane is the focused one of the view on screen.
    pub fn on_screen(&self, id: &str) -> bool {
        self.active.as_deref() == Some(id)
            && self
                .shown_group()
                .is_none_or(|g| {
                    let mut found = false;
                    visit_panes(&g.layout, &mut |session| found |= session == id);
                    found
                })
    }

    /// `byStart`: sessions in the order they started.
    fn by_start(&self, list: &mut [usize]) {
        list.sort_by(|&a, &b| {
            let (a, b) = (&self.screens[a].info, &self.screens[b].info);
            a.started_at
                .cmp(&b.started_at)
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    /// A row joins the list that Ctrl+Shift+Up and Down step through.
    pub fn note_row(&self, key: &str) {
        self.rows.borrow_mut().push(key.to_owned());
    }

    /// What a screen reader gets of a tree row: a button with a name, as the
    /// desktop rows are. `open`: the fold of a row with rows under it. The
    /// window has the focus for the whole tree, so the current row reports
    /// the focus while the keys are in the tree. Call it after `note_row`.
    pub fn row_a11y<E: StatefulInteractiveElement>(
        &self,
        row: E,
        key: &str,
        name: impl Into<SharedString>,
        open: Option<bool>,
    ) -> E {
        let mut row = row.role(gpui::Role::Button).aria_label(name);
        if let Some(id) = key.strip_prefix("session:") {
            row = row.aria_selected(self.tree_selection.contains(id));
        }
        let row = match open {
            Some(open) => row.aria_expanded(open),
            None => row,
        };
        // One row reports the focus in a frame: the only one with this key.
        let once = || self.rows.borrow().iter().filter(|k| k.as_str() == key).count() <= 1;
        if self.keys == Keys::Tree && self.current.as_deref() == Some(key) && once() {
            row.aria_active_descendant()
        } else {
            row
        }
    }

    /// `stateLabel`: the state word, with the note when there is one.
    pub fn state_label(s: &SessionInfo) -> String {
        let word = i18n::state_word(s.state);
        match crate::view::status_note(s).filter(|note| !note.is_empty()) {
            Some(note) => format!("{word}, {note}"),
            None => word.to_owned(),
        }
    }

    /// `sidebar.rowLabel`: what a screen reader reads of a session's row.
    pub fn row_label(agent: &str, title: &str, state: &str) -> String {
        i18n::fill(
            i18n::tr("sidebar.rowLabel"),
            &[("agent", agent), ("title", title), ("state", state)],
        )
    }

    /// Loose projects first, then fleets in order of their first visible project.
    pub(super) fn tree_sections(&self) -> Vec<(Option<String>, Vec<usize>)> {
        self.project_sections(false)
    }

    pub(crate) fn project_sections(&self, all: bool) -> Vec<(Option<String>, Vec<usize>)> {
        let mut sections: Vec<(Option<String>, Vec<usize>)> = vec![(None, Vec::new())];
        for (i, p) in self.projects.iter().enumerate() {
            // A workspace shows some projects.
            if !all && !self.shows(p) {
                continue;
            }
            match &p.fleet {
                None => sections[0].1.push(i),
                Some(f) => match sections.iter_mut().find(|(n, _)| n.as_ref() == Some(f)) {
                    Some(s) => s.1.push(i),
                    None => sections.push((Some(f.clone()), vec![i])),
                },
            }
        }
        sections
    }

    pub fn host_tree(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.tokens;
        self.observe_admiral(cx);
        self.rows.borrow_mut().clear();
        self.tree_selection.launch_at.borrow_mut().clear();
        self.previews.borrow_mut().clear();
        self.foldable.borrow_mut().clear();
        let mut list = div()
            .flex()
            .flex_col()
            .flex_none()
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if this.kbd {
                    this.kbd = false;
                    cx.notify();
                }
            }));
        if self.skippers_view {
            list = list.children(self.skipper_rows(window, cx));
            return if self.endpoints().last() == Some(&self.hosts.shown) {
                self.skipper_tail(list)
            } else {
                list
            };
        }
        // The Skiff agent: one fixed row above the projects, with or without a session.
        let admiral_row = !self.remote() || self.connection.admiral_folder;
        let tree = self.tree_placement(admiral_row);
        if admiral_row {
            let admiral = self.admiral();
            let row = self.crew_row(Crew::Admiral, admiral, None, cx);
            list = if admiral.is_none() && !self.remote() {
                list.child(
                    div()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                this.admiral_menu(None, e.position);
                                cx.notify();
                            }),
                        )
                        .child(row),
                )
            } else {
                list.child(row)
            };
        }
        for (fleet, projects) in self.tree_sections() {
            // A head holds its projects. A fleet that hides its projects keeps
            // its Skipper and the sessions that need a look.
            let scope = fleet.as_ref().map(|name| format!("fleet:{name}"));
            let skipper = scope.as_deref().and_then(|s| tree.skippers.get(s).copied());
            let split = fleet
                .as_deref()
                .filter(|name| self.fleet_hidden(name))
                .map(|_| self.hidden_split(&projects));
            // With none of them, or with no project under Projects, the head is alone.
            let alone = match (&fleet, &split) {
                (Some(_), Some((shown, _))) => skipper.is_none() && shown.is_empty(),
                (Some(_), None) => false,
                (None, _) => projects.is_empty(),
            };
            let open = !self
                .folds
                .contains(&crate::fleet::section_key(fleet.as_deref()));
            list = list.child(self.section_head(
                fleet.as_deref(),
                split.as_ref().map(|(_, hidden)| *hidden),
                alone,
                cx,
            ));
            let none_here =
                !self.projects.is_empty() && !self.projects.iter().any(|p| self.shows(p));
            // The name field of a new fleet stands over the rows under its head.
            if let Some(name) = &fleet
                && let Some(field) = self.fleet_name_box(name, window, cx)
            {
                list = list.child(
                    div().relative().h(px(0.)).flex_none().child(
                        deferred(
                            div()
                                .absolute()
                                .top(px(-2.))
                                .left(px(4.))
                                .w(px(248.))
                                .child(field),
                        )
                        .with_priority(1),
                    ),
                );
            }
            if fleet.is_none() && (self.projects.is_empty() || none_here) {
                // `.note-row`: the one line of an empty tree.
                list = list.child(
                    div()
                        .min_h(px(40.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(16.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(rgb(t.rule))
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(if none_here {
                            i18n::tr("sidebar.noProjectsHere").to_owned()
                        } else if !self.connection.projects_loaded && self.remote() {
                            i18n::arg("sidebar.waitingFor", "host", &self.shown_host_name())
                        } else if !self.connection.projects_loaded {
                            i18n::tr("sidebar.loadingProjects").to_owned()
                        } else if self.remote() {
                            i18n::arg("sidebar.noProjectsOn", "host", &self.shown_host_name())
                        } else {
                            i18n::tr("sidebar.noProjects").to_owned()
                        }),
                );
            }
            if !open && !alone {
                continue;
            }
            // A fleet's Skipper is the first row under its head.
            if let (Some(scope), Some(i)) = (&scope, skipper) {
                list = list.child(self.crew_row(Crew::Fleet, Some(i), Some(scope), cx));
            }
            match split {
                Some((shown, _)) => {
                    for i in shown {
                        list = list.child(self.session_row(i, EDGE, window, cx));
                    }
                }
                None => {
                    for pi in projects {
                        list = list.children(self.project_rows(pi, &tree, window, cx));
                    }
                }
            }
        }

        if !tree.outside.is_empty() {
            list = list.child(self.head("outside-head", i18n::tr("sidebar.outside"), false, cx));
            for (i, place) in tree.outside {
                list = list.child(self.session_at(i, EDGE, Some(place), window, cx));
            }
        }

        if !tree.other.sessions.is_empty() || !tree.other.groups.is_empty() {
            list = list.child(self.head("other-head", i18n::tr("sidebar.other"), false, cx));
            for group in &tree.other.groups {
                list = list.children(self.group_rows(group, EDGE, window, cx));
            }
            for i in tree.other.sessions {
                list = list.child(self.session_row(i, EDGE, window, cx));
            }
        }

        list.pb(px(8.))
    }

    /// A section head: 28px of quiet words with 12px above. The Projects
    /// head carries the + that adds a project.
    fn head(
        &self,
        id: impl Into<SharedString>,
        label: &str,
        add: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let id: SharedString = id.into();
        div()
            .id(id.clone())
            .flex()
            .items_center()
            .flex_none()
            .h(px(28.))
            .mt(px(12.))
            .pl(px(EDGE))
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(t.text_3))
            .child(div().flex_1().min_w_0().truncate().child(label.to_owned()))
            .when(add, |d| {
                d.child(
                    // `.tree-head-add`: no stop. Its action is in the Ctrl+Shift+M menu.
                    self.icon_btn(format!("{id}-add"), "plus", i18n::tr("sidebar.addProject"), 14., (28., 28.))
                        .w(px(40.))
                        .h_full()
                        .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                            this.add_project_menu(e.position(), cx);
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    fn launch_anchor(&self, w: &Worktree) -> AnyElement {
        let positions = self.tree_selection.launch_at.clone();
        let path = w.path.clone();
        canvas(
            move |bounds, _, _| {
                positions
                    .borrow_mut()
                    .insert(path, point(bounds.right(), bounds.top()));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// Only the button that opened the menu stays lit, including under a flyout.
    fn project_button_expanded(&self, p: &Project, bare: bool) -> bool {
        use crate::ui::{Act, Entry, Item};

        let Some(mut menu) = self.ctx.as_ref() else {
            return false;
        };
        if self.hosts.background {
            return false;
        }
        while let Some(parent) = menu.parent.as_deref() {
            menu = parent;
        }
        if menu.state.launch_layouts.is_some() {
            // A bare worktree borrows the project button for New session.
            return bare
                && menu.entries.iter().any(|entry| {
                    matches!(entry, Entry::Item(Item { act: Act::StartAt(path, _), .. })
                        if path == &p.worktrees[0].path)
                });
        }
        // Clicks anchor at the right edge. Right-clicks and keys open inside the row.
        menu.at.x == self.tree_scroll.bounds().right() && menu.title == p.path.to_string_lossy()
    }

    fn project_rows(
        &self,
        pi: usize,
        tree: &TreePlacement<'_>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = self.tokens;
        let p = &self.projects[pi];
        let key = format!("project:{}", p.name);
        let open = !self.folds.contains(&key);
        let current = self.current.as_deref() == Some(&key);
        let pc = self.project_color(Some(p));
        let bare = bare_worktree(p);
        let wts = &p.worktrees;
        let skipper = tree.skippers.get(p.name.as_str()).copied();
        let has_children = if p.error.is_some() {
            skipper.is_some()
        } else {
            !bare
            || skipper.is_some()
            || tree.worktrees.contains_key(&(pi, 0))
            // A project with one worktree shows its changes under its own row.
            || p.files
            || crate::changes::shows_changes(p)
                && wts.first().is_some_and(|w| {
                    self.changes_of(&w.path, cx)
                        .is_some_and(|c| !c.files.is_empty())
                })
        };
        let mut rows = Vec::new();
        self.note_row(&key);
        if has_children {
            self.foldable.borrow_mut().insert(key.clone());
        }
        let ringed = self.ringed(&key);

        let badge = div()
            .size(px(20.))
            .flex_none()
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba_of(pc, 0.1))
            .font_family("JetBrains Mono")
            .text_size(px(10.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(pc))
            .child(p.short.clone());
        // A project icon replaces the letters.
        let badge = match self.icons.get(&p.name) {
            Some(file) => div()
                .size(px(20.))
                .flex_none()
                .rounded(px(4.))
                .overflow_hidden()
                .child(img(file.clone()).size(px(20.))),
            None => badge,
        };
        let expanded = self.project_button_expanded(p, bare);
        let group_name = SharedString::from(format!("prow-{}-{}", self.hosts.generation, p.name));
        let row = div()
            .id(SharedString::from(key.clone()))
            .map(|d| self.row_a11y(d, &key, p.name.clone(), has_children.then_some(open)))
            .group(group_name.clone())
            .when(bare, |d| self.session_target(d, crate::drag::Target::Out(p.worktrees[0].path.clone()), cx))
            .when(bare, |d| d.relative().child(self.launch_anchor(&p.worktrees[0])))
            .h(px(PROJECT_ROW))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(EDGE))
            .when(has_children, |d| d.cursor_pointer())
            .when(current, |d| {
                let at = self.tree_selection.project_menu_at.clone();
                d.relative()
                    .child(
                        canvas(
                            move |b, _, _| at.set(Some(point(b.left() + px(24.), b.bottom()))),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .bg(t.row_sel())
                    .border_l_2()
                    .border_color(rgb(t.sel_bar))
                    .pl(px(EDGE - 2.))
            })
            .when(ringed, |d| d.border_t_1().border_b_1())
            .when(!current && has_children, |d| d.hover(|s| s.bg(t.hover())))
            .child(badge)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
                    .child(p.name.clone()),
            )
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    self.tip(
                        div()
                            .id(SharedString::from(format!("{key}-alert")))
                            // `errorMark`: the fault is the mark's name.
                            .role(gpui::Role::Image)
                            .aria_label(e.clone())
                            .relative()
                            .text_color(rgb(t.error))
                            .child("!"),
                        e,
                    ),
                )
            })
            .when(!open, |d| {
                d.child(self.count_badges(tree.counts.get(&pi).copied().unwrap_or_default()))
            })
            .child(div().w(px(12.)).flex_none().when(has_children, |d| {
                d.child(
                    svg()
                        .path(icons::path("chevron"))
                        .size(px(14.))
                        .text_color(rgb(t.text_dim))
                        .when(!open, |s| {
                            s.with_transformation(Transformation::rotate(gpui::radians(
                                -std::f32::consts::FRAC_PI_2,
                            )))
                        })
                        .when(open && !current, |s| {
                            s.invisible()
                                .group_hover(group_name.clone(), |s| s.visible())
                        }),
                )
            }))
            .child({
                let name = p.name.clone();
                let id = SharedString::from(format!("{key}-more"));
                let label = i18n::arg("sidebar.menu", "name", &name);
                let anchor = std::rc::Rc::new(std::cell::Cell::new(None));
                let at = anchor.clone();
                let button = if expanded {
                    // An expanded quiet button keeps its hover fill under the menu.
                    gpui::base::Button::new(id)
                        .focusable(false)
                        .accessibility_label(label)
                        .flex_none()
                        .cursor_pointer()
                        .child(
                            div()
                                .size(px(28.))
                                .rounded(px(6.))
                                .bg(t.btn_fill())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    svg()
                                        .path(icons::path("more"))
                                        .size(px(14.))
                                        .text_color(rgb(t.text)),
                                ),
                        )
                } else {
                    self.icon_btn(id, "more", label, 14., (28., 28.))
                };
                button
                    .aria_expanded(expanded)
                    .relative()
                    .w(px(PROJECT_ROW))
                    .h_full()
                    .when(!current && !expanded, |d| {
                        d.invisible().group_hover(group_name, |s| s.visible())
                    })
                    .child(
                        canvas(move |b, _, _| at.set(Some(b.top_right())), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    // A press on the button cannot start a project drag.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.project_menu(&name, anchor.get().unwrap_or_else(|| e.position()));
                        cx.notify();
                    }))
            })
            .when(!self.remote() && self.projects.len() > 1, |d| {
                let (ink, ground, name) = (t.text, t.bg_raised, p.name.clone());
                let words = self.drop_label.clone();
                d.on_drag(
                    crate::drag::TreeDrag {
                        route: self.hosts.generation,
                        client: std::sync::Arc::downgrade(&self.connection.client),
                        projects: vec![p.name.clone()],
                        fleet: None,
                    },
                    move |_, _, _, cx| {
                        cx.new(|_| crate::drag::Ghost {
                            name: name.clone(),
                            label: words.clone(),
                            ink,
                            ground,
                        })
                    },
                )
            })
            .on_drag_move::<crate::drag::TreeDrag>({
                let (own, target) = (key.clone(), p.name.clone());
                let route = self.hosts.generation;
                cx.listener(
                    move |this, e: &DragMoveEvent<crate::drag::TreeDrag>, _, cx| {
                        if this.hosts.generation != route { return; }
                        let b = e.bounds;
                        if b.contains(&e.event.position) {
                            let at = f32::from(e.event.position.y - b.origin.y)
                                / f32::from(b.size.height).max(1.);
                            let drag = e.drag(cx).clone();
                            this.tree_drop = this.drop_on_project(&drag, &target, at);
                            cx.notify();
                        } else if this.tree_drop.as_ref().is_some_and(|d| d.key == own) {
                            this.tree_drop = None;
                            cx.notify();
                        }
                    },
                )
            })
            .on_drop(cx.listener(|this, drag: &crate::drag::TreeDrag, _, cx| {
                this.release_drop(drag, cx);
                cx.notify();
            }))
            .when_some(
                self.tree_drop.clone().filter(|d| d.key == key),
                |d, drop| match drop.mark {
                    crate::drag::Mark::Before => d.border_t_2().border_color(rgb(t.working)),
                    crate::drag::Mark::After => d.border_b_2().border_color(rgb(t.working)),
                    // A frame around the row that takes the drop.
                    crate::drag::Mark::Into => d.border_2().border_color(rgb(t.text)),
                },
            )
            .on_mouse_down(MouseButton::Right, {
                let name = p.name.clone();
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.project_menu(&name, e.position);
                    cx.notify();
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tree_selection = Default::default();
                let k = key.clone();
                if this.current.as_deref() == Some(&k) && has_children {
                    if !this.folds.remove(&k) {
                        this.folds.insert(k.clone());
                    }
                } else if has_children && this.folds.contains(&k) {
                    this.folds.remove(&k);
                }
                this.selected_project = k.strip_prefix("project:").map(str::to_owned);
                this.current = Some(k);
                this.keys = Keys::Tree;
                cx.notify();
            }));
        rows.push(row.into_any_element());
        if !open {
            return rows;
        }
        // The project Skipper sits first under its project, in the worktree column.
        if let Some(i) = skipper {
            rows.push(self.crew_row(Crew::Project, Some(i), Some(&p.name), cx));
        }
        for (wi, w) in wts.iter().enumerate() {
            let children = tree.worktrees.get(&(pi, wi));
            let indent = if bare { IN_PROJECT } else { IN_WORKTREE };
            if !bare {
                // Nothing under the worktree: no chevron and no fold.
                let kids = children.is_some()
                    || p.files
                    || crate::changes::shows_changes(p)
                        && self
                            .changes_of(&w.path, cx)
                            .is_some_and(|c| !c.files.is_empty());
                let unfolded = kids && !self.folds.contains(&w.path.display().to_string());
                rows.push(self.worktree_row(p, w, kids, unfolded, cx));
                if !unfolded {
                    continue;
                }
            }
            if let Some(children) = children {
                for group in &children.groups {
                    rows.extend(self.group_rows(group, indent, window, cx));
                }
                for &i in &children.sessions {
                    rows.push(self.session_row(i, indent, window, cx));
                }
            }
            rows.extend(self.changes_rows(p, w, indent, cx));
            rows.extend(self.files_rows(p, w, indent, cx));
        }
        rows.push(div().h(px(6.)).flex_none().into_any_element());
        rows
    }

    fn worktree_row(
        &self,
        p: &Project,
        w: &Worktree,
        kids: bool,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let key = w.path.display().to_string();
        let current = self.current.as_deref() == Some(key.as_str());
        let name = w.branch.clone().unwrap_or_else(|| {
            if w.head.is_empty() {
                crate::base_name(&w.path)
            } else {
                "(detached)".into()
            }
        });
        self.note_row(&key);
        if kids {
            self.foldable.borrow_mut().insert(key.clone());
        }
        // The rows under an open worktree show the detail.
        let counts = (!open && crate::changes::shows_changes(p))
            .then(|| self.changes.get(&w.path))
            .flatten()
            .filter(|c| !c.files.is_empty())
            .map(|c| {
                c.files.iter().fold((0, 0), |(add, del), f| {
                    (add + f.added.unwrap_or(0), del + f.removed.unwrap_or(0))
                })
            });
        let chevron_group = SharedString::from(format!("wt-{}-{key}", self.hosts.generation));
        let ringed = self.ringed(&key);
        let group_name = chevron_group.clone();
        let (cwd, title, project) = (w.path.clone(), crate::start_in(w), p.name.clone());
        let row_project = p.name.clone();
        let unavailable = self.hosts.down || p.error.is_some();
        let start_in = i18n::arg("sidebar.startIn", "name", &name);
        div()
            .id(SharedString::from(format!("wt:{key}")))
            .relative()
            .child(self.launch_anchor(w))
            .map(|d| self.row_a11y(d, &key, name.clone(), kids.then_some(open)))
            .map(|d| self.session_target(d, crate::drag::Target::Out(w.path.clone()), cx))
            .group(group_name.clone())
            .h(px(ROW))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(IN_PROJECT))
            .cursor_pointer()
            .when(current, |d| {
                d.bg(t.row_sel())
                    .border_l_2()
                    .border_color(rgb(t.sel_bar))
                    .pl(px(IN_PROJECT - 2.))
            })
            .when(ringed, |d| d.border_t_1().border_b_1())
            .when(!current, |d| d.hover(|s| s.bg(t.hover())))
            .child(
                svg()
                    .path(icons::path("branch"))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.text_dim)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family("JetBrains Mono")
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(name),
            )
            .child(
                // The fill keeps 1px clear of the row's edges.
                self.icon_btn(
                    format!("wt-plus:{key}"),
                    "plus",
                    start_in,
                    14.,
                    (28., ROW - 2.),
                )
                .w(px(40.))
                .h_full()
                .when(unavailable, |d| d.invisible())
                .when(!current && !unavailable, |d| {
                    d.invisible().group_hover(group_name, |s| s.visible())
                })
                .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.current = Some(cwd.display().to_string());
                    this.tree_launch(&project, cwd.clone(), title.clone(), e.position());
                    cx.notify();
                })),
            )
            .on_mouse_down(MouseButton::Right, {
                let (name, path) = (p.name.clone(), w.path.clone());
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.worktree_menu(&name, &path, e.position);
                    cx.notify();
                })
            })
            .when_some(counts, |d, (add, del)| {
                let quiet = |ink: u32| rgb(crate::theme::mix(ink, t.bg_panel, 0.35));
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(4.))
                        .font_family("JetBrains Mono")
                        .text_size(px(11.))
                        .child(div().text_color(quiet(t.ok)).child(format!("+{add}")))
                        .child(div().text_color(quiet(t.error)).child(format!("−{del}"))),
                )
            })
            .child(div().w(px(16.)).mr(px(8.)).flex_none().when(kids, |d| {
                d.child(
                    svg()
                        .path(icons::path("chevron"))
                        .size(px(14.))
                        .text_color(rgb(t.text_dim))
                        .when(!open, |s| {
                            s.with_transformation(Transformation::rotate(gpui::radians(
                                -std::f32::consts::FRAC_PI_2,
                            )))
                        })
                        .when(open && !current, |s| {
                            s.invisible().group_hover(chevron_group, |s| s.visible())
                        }),
                )
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tree_selection = Default::default();
                // A click on the current row opens or folds it. On another row it opens it.
                if kids && this.current.as_deref() == Some(key.as_str()) {
                    if !this.folds.remove(&key) {
                        this.folds.insert(key.clone());
                    }
                } else {
                    this.folds.remove(&key);
                }
                this.selected_project = Some(row_project.clone());
                this.current = Some(key.clone());
                this.keys = Keys::Tree;
                cx.notify();
            }))
            .into_any_element()
    }

    pub(crate) fn group_row_style(
        &self,
        row: Stateful<Div>,
        indent: f32,
        current: bool,
        ringed: bool,
    ) -> Stateful<Div> {
        let t = self.tokens;
        row.h(px(ROW))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(indent))
            .cursor_pointer()
            .when(current, |d| {
                d.bg(t.row_sel())
                    .border_l_2()
                    .border_color(rgb(t.sel_bar))
                    .pl(px(indent - 2.))
            })
            .when(ringed, |d| d.border_t_1().border_b_1())
            .when(!current, |d| d.hover(|s| s.bg(t.hover())))
            .map(|d| self.selection_cursor(d, current))
    }

    pub(crate) fn group_label(
        &self,
        what: &crate::ui::Renaming,
        name: &str,
        current: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        if let Some(field) = self.rename_field(what, true, window, cx) {
            return field.into_any_element();
        }
        let t = self.tokens;
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(px(13.))
            .text_color(rgb(if current { t.text } else { t.text_3 }))
            .child(name.to_owned())
            .into_any_element()
    }

    pub(crate) fn group_disclosure(&self, name: &str, open: bool) -> gpui::base::Button {
        let t = self.tokens;
        gpui::base::Button::new("group-fold")
            .focusable(false)
            .accessibility_label(format!(
                "{} {}",
                i18n::tr(if open { "gpui.fold" } else { "gpui.unfold" }),
                name
            ))
            .aria_expanded(open)
            .px(px(8.))
            .h_full()
            .cursor_pointer()
            .child(
                svg().path(icons::path("chevron")).size(px(14.))
                    .text_color(rgb(t.text_dim))
                    .when(!open, |s| s.with_transformation(Transformation::rotate(
                        gpui::radians(-std::f32::consts::FRAC_PI_2)))),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    fn group_rows(
        &self,
        group: &GroupRows,
        indent: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = self.tokens;
        let g = &self.connection.groups[group.index];
        let gid = g.id.clone();
        let menu_gid = g.id.clone();
        let key = format!("group:{gid}");
        let current = self.current.as_deref() == Some(key.as_str());
        self.note_row(&key);
        let ringed = self.ringed(&key);
        let kids = !group.members.is_empty();
        if kids {
            self.foldable.borrow_mut().insert(key.clone());
        }
        let open = kids && !self.folds.contains(&key);
        let mark = self.group_mark(&gid);
        let label = match mark {
            Some(full) => i18n::arg(
                if full { "gpui.fullGroup" } else { "gpui.partialGroup" },
                "name",
                &g.name,
            ),
            None => g.name.clone(),
        };
        let gc = t.group_ink_at(group.index);
        let mut rows = vec![
            div()
                .id(SharedString::from(key.clone()))
                .map(|d| {
                    self.row_a11y(d, &key, label, kids.then_some(open))
                        .aria_selected(mark == Some(true))
                })
                .map(|d| self.group_row_style(d, indent, current, ringed))
                .when_some(mark, |d, full| {
                    d.when(!current, |d| d.bg(rgba_of(t.working, 0.16)))
                        .child(div().text_color(rgb(t.working)).child(if full { "✓" } else { "−" }))
                })
                .map(|d| self.group_drag(d, g))
                .map(|d| self.session_target(d, crate::drag::Target::Group(g.id.clone()), cx))
                .child(layout_glyph(&g.layout, gc, 14., 11.))
                .child(self.group_label(&crate::ui::Renaming::Group(gid.clone()), &g.name, current, window, cx))
                .when(kids, |d| d.child(
                    self.group_disclosure(&g.name, open)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.current = Some(key.clone());
                            this.keys = Keys::Tree;
                            this.fold_current(None, cx);
                            window.focus(&this.focus, cx);
                            cx.notify();
                        }))
                ))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.group_menu(&menu_gid, e.position);
                        cx.notify();
                    }),
                )
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if this.pick_click(format!("group:{gid}"), e.modifiers()) {
                        window.focus(&this.focus, cx);
                        return cx.notify();
                    }
                    if e.click_count() >= 2 {
                        this.start_rename(crate::ui::Renaming::Group(gid.clone()));
                        return cx.notify();
                    }
                    // The group is picked: the keys stay on its row.
                    this.tree_selection = Default::default();
                    this.show_group(&gid);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }))
                .into_any_element(),
        ];
        if open {
            for &i in &group.members {
                rows.push(self.session_row(i, indent + NESTED, window, cx));
            }
        }
        rows
    }

    pub fn session_row(
        &self,
        i: usize,
        indent: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.session_at(i, indent, None, window, cx)
    }

    fn session_at(
        &self,
        i: usize,
        indent: f32,
        place: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let screen = &self.screens[i];
        let s = &screen.info;
        let id = s.id.clone();
        let key = format!("session:{id}");
        let current = self.current.as_ref() == Some(&key) && !self.rows.borrow().contains(&key);
        self.note_row(&key);
        let ringed = current && self.ringed(&key);
        let on_screen = self.on_screen(&id);
        let waiting = s.state == SessionState::Waiting;
        let done = s.state == SessionState::Done;
        let kind = icons::agent_kind(s);
        let renaming =
            self.rename_field(&crate::ui::Renaming::Session(id.clone()), false, window, cx);
        let menu_id = id.clone();
        let title_color = if waiting && !current {
            t.waiting_text
        } else {
            t.text
        };
        let label = Self::row_label(
            &Self::agent_name(s),
            &self.task_title(s),
            &Self::state_label(s),
        );
        let (label, pencil) = self.row_draft(Some(s), label);
        let mut row = div()
            .id(SharedString::from(format!("session:{id}")))
            .map(|d| self.row_a11y(d, &format!("session:{id}"), label, None))
            .map(|d| self.session_drag(d, s, true))
            .map(|d| self.session_target(d, crate::drag::Target::Session(id.clone()), cx))
            .h(px(ROW))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(indent))
            .pr(px(16.))
            .cursor_pointer();
        row = if self.tree_selection.contains(&id) {
            row.bg(if current { t.row_sel() } else { rgba_of(t.working, 0.16) })
                .border_l_2()
                .border_color(rgb(t.working))
                .pl(px(indent - 2.))
        } else if waiting {
            let bg = if current {
                theme_mix(t.waiting, t.item, 0.68)
            } else {
                t.waiting_bg
            };
            row.bg(rgb(bg))
                .border_l_2()
                .border_color(rgb(t.waiting))
                .pl(px(indent - 2.))
        } else if current {
            row.bg(t.row_sel())
                .border_l_2()
                .border_color(rgb(t.sel_bar))
                .pl(px(indent - 2.))
        } else if on_screen {
            // The keys are elsewhere: the pane's row keeps the bar without the tint.
            row.border_l_2()
                .border_color(rgb(t.sel_bar))
                .pl(px(indent - 2.))
                .hover(|st| st.bg(t.hover()))
        } else {
            row.hover(|st| st.bg(t.hover()))
        };
        let row = self
            .selection_cursor(row, current)
            .when(ringed, |d| d.border_t_1().border_b_1());
        row.child(
            svg()
                .path(icons::path(kind))
                .size(px(14.))
                .flex_none()
                .text_color(rgba_of(
                    t.ink(icons::agent_color(kind)),
                    if done { 0.5 } else { 1. },
                )),
        )
        .map(|d| match renaming {
            // The row in rename: its name is a field, with the field's underline.
            Some(field) => d.border_b_1().border_color(rgb(t.working)).child(field),
            None => d
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(rgba_of(title_color, if done { 0.5 } else { 1. }))
                        .when(s.unread || waiting && current, |d| {
                            d.font_weight(FontWeight::MEDIUM)
                        })
                        .child(if place.is_some() || s.coordinator {
                            self.task_title(s)
                        } else {
                            screen.name()
                        }),
                )
                .children(place.map(|name| {
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family("JetBrains Mono")
                        .text_size(px(11.))
                        .text_color(rgb(t.text_dim))
                        .child(name.to_owned())
                }))
                .children(pencil)
                .children(self.state_mark(s)),
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.row_menu(&menu_id, e.position);
                cx.notify();
            }),
        )
        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
            if this.pick_click(format!("session:{id}"), e.modifiers()) {
                window.focus(&this.focus, cx);
                return cx.notify();
            }
            if e.click_count() >= 2 {
                // A double-click renames the session in place.
                this.start_rename(crate::ui::Renaming::Session(id.clone()));
            } else {
                // The keys stay on the row. Typing still reaches the terminal.
                this.tree_selection = Default::default();
                this.show_session(&id);
                this.keys = Keys::Tree;
            }
            window.focus(&this.focus, cx);
            cx.notify();
        }))
        .into_any_element()
    }

    /// Keep the accessible row name and the visible pencil in sync.
    pub(crate) fn row_draft(&self, s: Option<&SessionInfo>, label: String) -> (String, Option<Div>) {
        if s.is_some_and(|s| s.draft && self.has_live_input(s)) {
            let pencil = Self::mark_cell("tools-pencil", self.tokens.text_3, 11.);
            (format!("{label}, {}", i18n::tr("watchInput.draft")), Some(pencil))
        } else {
            (label, None)
        }
    }

    fn mark_cell(name: &'static str, color: u32, w: f32) -> Div {
        div()
            .w(px(18.))
            .h(px(12.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(
                svg()
                    .path(icons::path(name))
                    .size(px(w))
                    .text_color(rgb(color)),
            )
    }

    /// The mark for a session's state, as stateIcon.ts picks it. Idle and a
    /// shell at its prompt have none.
    pub fn state_mark(&self, s: &SessionInfo) -> Option<AnyElement> {
        let t = self.tokens;
        let failed = s.agent_exit.is_some_and(|c| c != 0);
        let (name, color, w) = match s.state {
            _ if failed => ("failed", t.waiting_text, 11.),
            SessionState::Working => ("working", t.working, 10.),
            SessionState::Waiting => ("bell", t.waiting, 11.),
            SessionState::Idle if s.unread => ("flag", t.text_3, 12.),
            SessionState::Idle => return None,
            SessionState::Done if s.exit_code.is_some_and(|c| c != 0) => {
                ("failed", t.waiting_text, 11.)
            }
            SessionState::Done => ("ok", t.done, 11.),
        };
        let mark = Self::mark_cell(name, color, w);
        Some(if name == "working" {
            // The water under the skiff.
            mark.relative()
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .h(px(1.))
                        .bg(rgba_of(t.working, 0.6)),
                )
                .into_any_element()
        } else {
            mark.into_any_element()
        })
    }

    pub fn rollup(&self, pi: Option<usize>) -> AnyElement {
        let mut counts = Counts::default();
        for s in &self.screens {
            if pi.is_none_or(|pi| self.session_place(&s.info).is_some_and(|pl| pl.project == pi)) {
                counts.add(&s.info);
            }
        }
        self.count_badges(counts)
    }

    fn count_badges(&self, counts: Counts) -> AnyElement {
        let t = self.tokens;
        let Counts { waiting, working, unread } = counts;
        let part = |icon: &'static str, color: u32, n: usize| {
            (n > 0).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .text_color(rgb(color))
                    .child(
                        svg()
                            .path(icons::path(icon))
                            .size(px(10.))
                            .text_color(rgb(color)),
                    )
                    .child(n.to_string())
            })
        };
        div()
            .flex()
            .gap(px(8.))
            .font_family("JetBrains Mono")
            .text_size(px(11.))
            .font_weight(FontWeight::BOLD)
            .children(part("bell", t.waiting_text, waiting))
            .children(part("working", t.working, working))
            .children(part("flag", t.text_3, unread))
            .into_any_element()
    }
}

/// `glyph` of layoutIcon.ts: one 1px box for each pane.
pub(crate) fn layout_glyph(
    layout: &skiff_core::group::Layout,
    color: u32,
    width: f32,
    height: f32,
) -> AnyElement {
    use skiff_core::group::{Layout, SplitDir};
    fn rects(l: &Layout, x: f32, y: f32, w: f32, h: f32, out: &mut Vec<[f32; 4]>) {
        match l {
            Layout::Pane { .. } => out.push([x, y, w, h]),
            Layout::Split { dir, ratio, a, b } if *dir == SplitDir::Row => {
                let aw = (w * *ratio as f32).round();
                rects(a, x, y, aw, h, out);
                rects(b, x + aw, y, w - aw, h, out);
            }
            Layout::Split { ratio, a, b, .. } => {
                let ah = (h * *ratio as f32).round();
                rects(a, x, y, w, ah, out);
                rects(b, x, y + ah, w, h - ah, out);
            }
        }
    }
    let mut out = Vec::new();
    rects(layout, 0., 0., width, height, &mut out);
    div()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .relative()
        .children(out.into_iter().map(|[x, y, w, h]| {
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .border_1()
                .border_color(rgb(color))
        }))
        .into_any_element()
}

fn theme_mix(a: u32, b: u32, t: f32) -> u32 {
    crate::theme::mix(a, b, t as f64)
}

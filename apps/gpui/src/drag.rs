//! External files follow terminal/fileDrop.ts. Session and group drags
//! follow workspace/drag.ts and workspace/view.ts.
//!
//! Drag a project's row or a fleet's head in the tree. Over a project, the
//! top and bottom quarters drop the drag next to it; the middle half makes a
//! fleet with a lone project, or joins the project's fleet. A fleet head
//! takes a project at the top of its fleet. The Projects head takes it out
//! of its fleet. A fleet moves whole, before or after another fleet.
//! `workspace/treeDrag.ts` and `fleets.ts` of the desktop app.
use crate::i18n;
use crate::side::groups::RegionDrag;
use gpui::{
    AppContext, Bounds, Context, Div, DragMoveEvent, ExternalPaths, InteractiveElement,
    InputEvent, IntoElement, ParentElement, Pixels, Point, Render, Stateful, StatefulInteractiveElement,
    Styled, Window, div, point, px, rgb, size,
};

use skiff_core::group::{Group, Layout, SplitDir, is_slot};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

use crate::{
    Workspace,
    ui::{Act, Confirm},
};

/// What is in the air: one project, or a fleet with its projects.
#[derive(Clone)]
pub struct TreeDrag {
    pub route: u64,
    pub client: std::sync::Weak<skiff_client::Client>,
    pub projects: Vec<String>,
    /// A fleet moves whole and keeps its name.
    pub fleet: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Before,
    After,
    Into,
}

/// What a drop does: where the moved projects land, and the fleet they end in.
#[derive(Clone, PartialEq)]
pub struct TreeDrop {
    /// The project the moved ones land next to.
    pub anchor: String,
    pub after: bool,
    /// The moved projects' fleet after the drop. `None`: a fleet moves whole.
    pub fleet: Option<Option<String>>,
    /// A drop on a lone project: it goes into the new fleet too.
    pub make: Option<String>,
    /// The row that shows the drop, and how.
    pub key: String,
    pub mark: Mark,
    pub label: String,
}

/// The name at the pointer while a row is in the air.
pub struct Ghost {
    pub name: String,
    /// What a drop here does. The rows set it while the pointer moves.
    pub label: std::rc::Rc<std::cell::RefCell<String>>,
    pub ink: u32,
    pub ground: u32,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let chip = |words: String| {
            div()
                .px(px(8.))
                .py(px(3.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(self.ink))
                .bg(rgb(self.ground))
                .child(words)
        };
        let label = self.label.borrow().clone();
        div()
            .flex()
            .gap(px(6.))
            .text_color(rgb(self.ink))
            .text_size(px(12.))
            .font_family("Inter")
            .child(chip(self.name.clone()))
            .children((!label.is_empty()).then(|| chip(label)))
    }
}

impl Workspace {
    fn tree_drag_live(&self, drag: &TreeDrag) -> bool {
        self.hosts.generation == drag.route
            && !self.remote()
            && !self.hosts.down
            && !self.hosts.background
            && drag.client.ptr_eq(&std::sync::Arc::downgrade(&self.connection.client))
    }

    fn fleet_of(&self, name: &str) -> Vec<&str> {
        self.projects
            .iter()
            .filter(|p| p.fleet.as_deref() == Some(name))
            .map(|p| p.name.as_str())
            .collect()
    }

    /// Every project in saved order, each fleet's projects together where its first one is.
    fn project_order(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in &self.projects {
            if out.contains(&p.name) {
                continue;
            }
            match &p.fleet {
                None => out.push(p.name.clone()),
                Some(f) => out.extend(self.fleet_of(f).into_iter().map(str::to_owned)),
            }
        }
        out
    }

    /// The words at the drop for a project that changes fleet.
    fn into_label(&self, moving: &str, fleet: Option<&str>) -> String {
        let from = self
            .projects
            .iter()
            .find(|p| p.name == moving)
            .and_then(|p| p.fleet.clone());
        match (fleet, from) {
            (Some(name), _) => i18n::arg("fleet.dropAdd", "name", &name),
            (None, Some(from)) => i18n::arg("fleet.dropOut", "name", &from),
            (None, None) => String::new(),
        }
    }

    /// The drop over the project row `target`, `at` 0..1 down the row.
    pub fn drop_on_project(&self, drag: &TreeDrag, target: &str, at: f32) -> Option<TreeDrop> {
        if !self.tree_drag_live(drag) {
            return None;
        }
        let q = self.projects.iter().find(|p| p.name == target)?;
        let key = format!("project:{target}");
        if let Some(fleet) = &drag.fleet {
            // A fleet lands before or after another fleet, whole.
            let name = q.fleet.as_deref()?;
            if name == fleet {
                return None;
            }
            let other = self.fleet_of(name);
            let before = at < 0.5;
            return Some(TreeDrop {
                anchor: if before {
                    other.first()?
                } else {
                    other.last()?
                }
                .to_string(),
                after: !before,
                fleet: None,
                make: None,
                key,
                mark: if before { Mark::Before } else { Mark::After },
                label: String::new(),
            });
        }
        let moving = drag.projects.first()?;
        let p = self.projects.iter().find(|p| p.name == *moving)?;
        if p.name == q.name {
            return None;
        }
        let q_fleet = q.fleet.clone();
        if (0.25..=0.75).contains(&at) {
            if q_fleet.is_some() && q_fleet == p.fleet {
                return None;
            }
            return Some(match &q_fleet {
                Some(f) => TreeDrop {
                    anchor: q.name.clone(),
                    after: true,
                    fleet: Some(Some(f.clone())),
                    make: None,
                    key,
                    mark: Mark::Into,
                    label: self.into_label(moving, Some(f)),
                },
                None => TreeDrop {
                    anchor: q.name.clone(),
                    after: true,
                    fleet: Some(None),
                    make: Some(q.name.clone()),
                    key,
                    mark: Mark::Into,
                    label: i18n::tr("fleet.dropMake").into(),
                },
            });
        }
        let before = at < 0.25;
        Some(TreeDrop {
            anchor: q.name.clone(),
            after: !before,
            label: if q_fleet != p.fleet {
                self.into_label(moving, q_fleet.as_deref())
            } else {
                String::new()
            },
            fleet: Some(q_fleet),
            make: None,
            key,
            mark: if before { Mark::Before } else { Mark::After },
        })
    }

    /// The drop over a section head: a fleet's, or Projects (`None`).
    pub fn drop_on_head(&self, drag: &TreeDrag, head: Option<&str>, at: f32) -> Option<TreeDrop> {
        if !self.tree_drag_live(drag) {
            return None;
        }
        let key = crate::fleet::section_key(head);
        if let Some(fleet) = &drag.fleet {
            let name = head.filter(|n| *n != fleet)?;
            let other = self.fleet_of(name);
            let before = at < 0.5;
            return Some(TreeDrop {
                anchor: if before {
                    other.first()?
                } else {
                    other.last()?
                }
                .to_string(),
                after: !before,
                fleet: None,
                make: None,
                key,
                mark: if before { Mark::Before } else { Mark::After },
                label: String::new(),
            });
        }
        let moving = drag.projects.first()?;
        let p = self.projects.iter().find(|p| p.name == *moving)?;
        match head {
            Some(name) => {
                // The top of the fleet.
                let first = self.fleet_of(name).first().map(|s| s.to_string())?;
                if first == *moving {
                    return None;
                }
                Some(TreeDrop {
                    anchor: first,
                    after: false,
                    fleet: Some(Some(name.to_owned())),
                    make: None,
                    key,
                    mark: Mark::Into,
                    label: if p.fleet.as_deref() == Some(name) {
                        String::new()
                    } else {
                        self.into_label(moving, Some(name))
                    },
                })
            }
            None => {
                // The top of the projects in no fleet.
                let first = self
                    .projects
                    .iter()
                    .find(|x| x.fleet.is_none())
                    .or(self.projects.first())?
                    .name
                    .clone();
                if first == *moving {
                    return None;
                }
                Some(TreeDrop {
                    anchor: first,
                    after: false,
                    fleet: Some(None),
                    make: None,
                    key,
                    mark: Mark::After,
                    label: self.into_label(moving, None),
                })
            }
        }
    }

    /// The release over a row: the drop the row showed. A project Skipper
    /// that comes under a running fleet Skipper is taken over first, after
    /// one confirm that names it. Cancel, or a preview that fails, changes
    /// nothing.
    pub fn release_drop(&mut self, drag: &TreeDrag, cx: &mut Context<Self>) {
        let Some(drop) = self.tree_drop.take() else {
            return;
        };
        if !self.tree_drag_live(drag) {
            return;
        }
        self.pending_drop = None;
        let moving = drag.projects.clone();
        let join = match (&drop.fleet, &drop.make) {
            (Some(Some(fleet)), None) if self.skipper_of(&format!("fleet:{fleet}")).is_some() => {
                moving
                    .iter()
                    .find(|name| {
                        self.skipper_of(name).is_some()
                            && self
                                .projects
                                .iter()
                                .any(|p| p.name == **name && p.fleet.as_ref() != Some(fleet))
                    })
                    .map(|name| (name.clone(), fleet.clone()))
            }
            _ => None,
        };
        let Some((project, fleet)) = join else {
            return self.place_drop(moving, drop, cx);
        };
        self.pending_drop = Some((moving, drop));
        let (to, joins) = (fleet.clone(), project.clone());
        self.bg_client(
            cx,
            move |client| async move {
                skiff_client::fleet::preview(&client, &to, Some(&joins))
                    .await
                    .map_err(|e| format!("{e:#}"))
            },
            move |this, preview: Result<Vec<skiff_client::fleet::Taken>, String>, cx| match preview
            {
                Err(e) => {
                    this.pending_drop = None;
                    this.error = Some(e);
                }
                Ok(taken) if taken.is_empty() => {
                    if let Some((moving, drop)) = this.pending_drop.take() {
                        this.place_drop(moving, drop, cx);
                    }
                }
                Ok(taken) => {
                    this.confirm = Some(Confirm {
                        title: i18n::fill(i18n::tr("skiffAgent.joinTitle"), &[("project", &project.to_string()), ("fleet", &fleet.to_string())]),
                        body: skiff_client::fleet::summary(&taken),
                        action: i18n::tr("skiffAgent.joinAction").into(),
                        act: Act::JoinFleet(project, fleet, taken),
                    });
                }
            },
        );
    }

    /// The fleets and the project order after the drop, saved in one write.
    /// A fleet left with one project goes away, unless its Skipper runs.
    pub fn place_drop(&mut self, moving: Vec<String>, d: TreeDrop, cx: &mut Context<Self>) {
        let mut order: Vec<String> = self
            .project_order()
            .into_iter()
            .filter(|n| !moving.contains(n))
            .collect();
        let Some(at) = order.iter().position(|n| *n == d.anchor) else {
            return;
        };
        let at = at + usize::from(d.after);
        for (i, name) in moving.iter().enumerate() {
            order.insert(at + i, name.clone());
        }
        // The first "Fleet N" no fleet uses.
        let made = d.make.as_ref().map(|_| {
            let mut n = 1;
            while self
                .projects
                .iter()
                .any(|p| p.fleet.as_deref() == Some(format!("Fleet {n}").as_str()))
            {
                n += 1;
            }
            format!("Fleet {n}")
        });
        let was = |name: &str| {
            self.projects
                .iter()
                .find(|p| p.name == name)
                .and_then(|p| p.fleet.clone())
        };
        let mut next: Vec<(String, Option<String>)> =
            order.iter().map(|n| (n.clone(), was(n))).collect();
        for (name, fleet) in &mut next {
            if let Some(to) = &d.fleet
                && moving.contains(name)
            {
                *fleet = made.clone().or_else(|| to.clone());
            }
            if d.make.as_ref() == Some(name) {
                *fleet = made.clone();
            }
        }
        let size = |f: &str, next: &[(String, Option<String>)]| {
            next.iter().filter(|(_, x)| x.as_deref() == Some(f)).count()
        };
        let lone: Vec<String> = next
            .iter()
            .filter_map(|(_, f)| f.clone())
            .filter(|f| size(f, &next) == 1 && self.skipper_of(&format!("fleet:{f}")).is_none())
            .collect();
        for (_, fleet) in &mut next {
            if fleet.as_ref().is_some_and(|f| lone.contains(f)) {
                *fleet = None;
            }
        }
        let fleets: Vec<(String, String)> = next
            .iter()
            .filter(|(name, fleet)| was(name) != *fleet)
            .map(|(name, fleet)| (name.clone(), fleet.clone().unwrap_or_default()))
            .collect();
        // A project that leaves a fleet the workspace names stays in view.
        for (name, fleet) in &fleets {
            self.keep_in_view(name, (!fleet.is_empty()).then_some(fleet.as_str()));
        }
        let made = made.filter(|m| !lone.contains(m));
        self.project_edit(cx, move || {
            skiff_core::config::arrange_projects(&order, &fleets)
        });
        // A new fleet has its "Fleet N" name already: a field under its head
        // can give it another.
        if let Some(name) = made {
            self.input_open_selected(crate::fleet::NAME, &name);
            self.naming_fleet = Some((name, None));
        }
    }
}

// External files target only live session cells, including the header.
// Slots, the tree and the peek have no ExternalPaths handler.
impl Workspace {
    fn accepts_files(&self, i: usize) -> bool {
        let s = &self.screens[i];
        !s.exited
            && s.info.state != skiff_core::session::SessionState::Done
            && !self.peek_on()
            && !self.hosts.panel
            && self.naming_fleet.is_none()
            && !self.terminal_covered()
            && self.can_paste()
    }

    pub(crate) fn file_drop_target(&self, pane: Div, id: &str, cx: &Context<Self>) -> Div {
        let route = self.hosts.generation;
        let target = id.to_owned();
        let hover = target.clone();
        let exit = target.clone();
        pane.on_drag_move::<ExternalPaths>(cx.listener(
            move |this, e: &DragMoveEvent<ExternalPaths>, window, cx| {
                if this.hosts.generation != route {
                    return;
                }
                let Some(i) = this.find(&hover) else { return };
                let count = if e.bounds.contains(&e.event.position) && this.accepts_files(i) {
                    e.drag(cx).paths().len()
                } else {
                    0
                };
                // GPUI 0.3 checks input modality before translating FileDrop
                // to MouseMove. After a key, on_drop therefore sees no hovered
                // pane. Replay the move once as pointer input, never the drop.
                if count > 0 && window.last_input_was_keyboard() {
                    let event = e.event.clone();
                    window.defer(cx, move |window, cx| {
                        if cx.has_active_drag() && window.last_input_was_keyboard()
                            && window.mouse_position() == event.position
                        {
                            window.dispatch_event(event.to_platform_input(), cx);
                        }
                    });
                }
                if this.screens[i].drop_count != count {
                    this.screens[i].drop_count = count;
                    cx.notify();
                }
            },
        ))
        .on_file_drop_exit(cx.listener(move |this, _: &gpui::FileDropEvent, _, cx| {
            if route == this.hosts.generation
                && let Some(i) = this.find(&exit)
            {
                this.screens[i].drop_count = 0;
                cx.notify();
            }
        }))
        .on_drop(cx.listener(move |this, files: &ExternalPaths, window, cx| {
            if this.hosts.generation != route || files.paths().is_empty() {
                return;
            }
            let Some(i) = this.find(&target) else { return };
            this.screens[i].drop_count = 0;
            cx.notify();
            if !this.accepts_files(i) {
                return;
            }
            if this.active.as_deref() != Some(target.as_str()) {
                this.select(&target);
                this.current = Some(format!("session:{target}"));
                this.keys = crate::Keys::Terminal;
                window.focus(&this.focus, cx);
            }
            this.paste_files(files.paths().to_vec(), cx);
        }))
    }

    pub(crate) fn file_drop_preview(&self, i: usize, head: f32, cx: &Context<Self>) -> Option<Div> {
        let count = self.screens[i].drop_count;
        if count == 0 || !cx.has_active_drag() || !self.accepts_files(i) {
            return None;
        }
        let t = self.tokens;
        Some(
            div()
                .absolute()
                .inset_0()
                .top(px(head))
                .bg(crate::tree::rgba_of(t.working, 0.18))
                .border_2()
                .border_color(rgb(t.working))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .h(px(28.))
                        .pl(px(4.))
                        .pr(px(10.))
                        .flex()
                        .items_center()
                        .border_1()
                        .border_color(rgb(t.working))
                        .bg(rgb(t.bg_raised))
                        .text_color(rgb(t.text))
                        .text_size(px(12.))
                        .child(i18n::tn("drop.type", count, &[])),
                ),
        )
    }
}

// Session and group moves use the focused Host's tree and terminal area.
// The drag owns its preview so cancellation cannot leave a pending edit.
#[derive(Clone, PartialEq)]
pub(crate) enum Target {
    Session(String),
    Skipper(String),
    Group(String),
    Out(PathBuf),
    Area,
}

struct Moving {
    regions: Option<RegionDrag>,
    route: u64,
    client: std::sync::Weak<skiff_client::Client>,
    ids: Vec<String>,
    group: Option<String>,
    hover: Rc<RefCell<Option<Hover>>>,
}

struct Hover {
    target: Target,
    bounds: Bounds<Pixels>,
    preview: Option<Bounds<Pixels>>,
    label: Option<String>,
    refused: bool,
    edge: Option<(String, usize)>,
}

struct SessionGhost {
    name: String,
    hover: Rc<RefCell<Option<Hover>>>,
    offset: Point<Pixels>,
    tokens: crate::theme::Tokens,
}

impl Render for SessionGhost {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.tokens;
        let hover = self.hover.borrow();
        let h = hover.as_ref();
        let refused = h.is_some_and(|h| h.refused);
        let label = h.and_then(|h| h.label.as_ref()).unwrap_or(&self.name);
        let origin = window.mouse_position() - self.offset;
        div()
            .relative()
            .children(h.and_then(|h| h.preview).map(|r| {
                div()
                    .absolute()
                    .left(r.origin.x - origin.x)
                    .top(r.origin.y - origin.y)
                    .w(r.size.width)
                    .h(r.size.height)
                    .bg(crate::tree::rgba_of(t.working, 0.18))
                    .border_2()
                    .border_color(rgb(t.working))
            }))
            .child(
                div()
                    .absolute()
                    .left(self.offset.x + px(12.))
                    .top(self.offset.y + px(12.))
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px(px(10.))
                    .max_w(px(280.))
                    .border_1()
                    .border_color(rgb(if refused { t.error } else { t.working }))
                    .bg(rgb(t.bg_raised))
                    .text_color(rgb(if refused { t.error } else { t.text }))
                    .text_size(px(12.))
                    .child(label.clone()),
            )
    }
}

enum Move {
    Region(Layout),
    Order(Vec<String>),
    Single(String),
    Out,
    Layout(Option<Group>, Layout, String, bool),
}

fn pane(id: &str) -> Layout {
    Layout::Pane {
        session: id.to_owned(),
    }
}

pub(crate) fn split(dir: SplitDir, a: Layout, b: Layout) -> Layout {
    Layout::Split {
        dir,
        ratio: 0.5,
        a: Box::new(a),
        b: Box::new(b),
    }
}

pub(crate) fn block(ids: &[String]) -> Layout {
    match ids {
        [a] => pane(a),
        [a, b] => split(SplitDir::Row, pane(a), pane(b)),
        [a, b, c] => split(SplitDir::Row, pane(a), split(SplitDir::Col, pane(b), pane(c))),
        [a, b, c, d] => split(
            SplitDir::Col,
            split(SplitDir::Row, pane(a), pane(b)),
            split(SplitDir::Row, pane(c), pane(d)),
        ),
        _ => unreachable!("one to four panes"),
    }
}

pub(crate) fn replace(layout: &mut Layout, id: &str, next: Layout) {
    match layout {
        Layout::Pane { session } if session == id => *layout = next,
        Layout::Pane { .. } => {}
        Layout::Split { a, b, .. } => {
            if a.sessions().iter().any(|s| s == id) {
                replace(a, id, next);
            } else {
                replace(b, id, next);
            }
        }
    }
}

pub(crate) fn bisect(mut r: Bounds<Pixels>, dir: SplitDir, fraction: f32, second: bool) -> Bounds<Pixels> {
    let (start, length) = if dir == SplitDir::Row {
        (&mut r.origin.x, &mut r.size.width)
    } else {
        (&mut r.origin.y, &mut r.size.height)
    };
    let first = px((f32::from(*length) * fraction).round());
    if second {
        *start += first;
        *length -= first;
    } else {
        *length = first;
    }
    r
}

fn cell(layout: &Layout, r: Bounds<Pixels>, p: Point<Pixels>) -> (&str, Bounds<Pixels>) {
    match layout {
        Layout::Pane { session } => (session, r),
        Layout::Split { dir, ratio, a, b } => {
            let first = bisect(r, *dir, *ratio as f32, false);
            if first.contains(&p) {
                cell(a, first, p)
            } else {
                cell(b, bisect(r, *dir, *ratio as f32, true), p)
            }
        }
    }
}

fn swap(l: &mut Layout, a: &str, b: &str) {
    match l {
        Layout::Pane { session } if session == a => *session = b.to_owned(),
        Layout::Pane { session } if session == b => *session = a.to_owned(),
        Layout::Pane { .. } => {}
        Layout::Split {
            a: left, b: right, ..
        } => {
            swap(left, a, b);
            swap(right, a, b);
        }
    }
}

/// The same rounded edges as the pane renderer, including nested regions.
pub(crate) fn region_bounds(
    layout: &Layout,
    id: &str,
    bounds: Bounds<Pixels>,
) -> Option<(String, Bounds<Pixels>)> {
    match layout {
        Layout::Pane { session } => (session == id).then_some((String::new(), bounds)),
        Layout::Split { dir, ratio, a, b } => {
            for (child, step, second) in [(a, 'a', false), (b, 'b', true)] {
                if let Some((mut path, rect)) =
                    region_bounds(child, id, bisect(bounds, *dir, *ratio, second))
                {
                    path.insert(0, step);
                    return Some((path, rect));
                }
            }
            None
        }
    }
}

/// Hit-test the displayed tree, then insert into the saved tree after
/// removing the source. Local Skipper groups can have hidden leaves.
fn area_split(
    now: &Layout,
    mut base: Layout,
    ids: &[String],
    maximized: Option<&String>,
    h: &mut Hover,
    pos: Point<Pixels>,
) -> Option<Layout> {
    let r = h.bounds;
    let distances = |r: Bounds<Pixels>| {
        [
            f32::from(pos.x - r.left()),
            f32::from(r.right() - pos.x) - 1.,
            f32::from(pos.y - r.top()),
            f32::from(r.bottom() - pos.y) - 1.,
        ]
    };
    let nearest = |d: &[f32; 4]| (0..4).min_by(|&a, &b| d[a].total_cmp(&d[b])).unwrap();
    let d = distances(r);
    let side = nearest(&d);
    let hold = if h.edge.as_ref().is_some_and(|(id, _)| id.is_empty()) {
        6.
    } else {
        0.
    };
    let rim = if side == 2 { 8. } else { 28. };
    let (target, rect, edge) = if d[side] < rim + hold {
        ("", r, side)
    } else {
        let (id, rect) = match maximized {
            Some(id) => (id.as_str(), r),
            None => cell(now, r, pos),
        };
        if ids.iter().any(|s| s == id) {
            return None;
        }
        let x = (pos.x - rect.left()) / rect.size.width;
        let y = (pos.y - rect.top()) / rect.size.height;
        let d = [x, 1. - x, y, 1. - y];
        let mut edge = nearest(&d);
        if let Some((last, old)) = &h.edge
            && last == id
            && d[*old] - d[edge] < 0.08
        {
            edge = *old;
        }
        (id, rect, edge)
    };
    h.edge = Some((target.to_owned(), edge));
    let dir = if edge < 2 {
        SplitDir::Row
    } else {
        SplitDir::Col
    };
    let second = edge % 2 == 1;
    h.preview = Some(bisect(rect, dir, 0.5, second));
    let wrap = |old| {
        if second {
            split(dir, old, block(ids))
        } else {
            split(dir, block(ids), old)
        }
    };
    if target.is_empty() {
        base = wrap(base);
    } else {
        replace(&mut base, target, wrap(pane(target)));
    }
    Some(base)
}

fn different_shape(now: &Layout, base: &Layout) -> bool {
    let mut shape = now.clone();
    fn flatten_ratios(l: &mut Layout) {
        if let Layout::Split { ratio, a, b, .. } = l {
            *ratio = 0.5;
            flatten_ratios(a);
            flatten_ratios(b);
        }
    }
    flatten_ratios(&mut shape);
    let mut next = base.clone();
    flatten_ratios(&mut next);
    shape != next
}

impl RegionDrag {
    fn plan(&self, source: &str, h: &mut Hover, pos: Point<Pixels>) -> Option<Move> {
        let from = self.member(source)?;
        match &h.target {
            Target::Skipper(id) => {
                let to = self.member(id)?;
                if from == to {
                    return None;
                }
                let mut next = self.saved().clone();
                swap(&mut next, from, to);
                h.label = Some(i18n::tr("view.swap").into());
                Some(Move::Region(next))
            }
            Target::Area => {
                let now = self.visible(self.saved())?;
                let base = self.saved().without(from)?;
                let next = area_split(&now, base, &[from.to_owned()], None, h, pos)?;
                let visible = self.visible(&next)?;
                if !different_shape(&now, &visible) {
                    return None;
                }
                // Removing the source may expand the target or move its origin.
                h.preview = Some(region_bounds(&visible, from, h.bounds)?.1);
                Some(Move::Region(next))
            }
            _ => None,
        }
    }
}

impl Workspace {
    fn drag_allowed(&self, local: bool) -> bool {
        !self.hosts.background
            && !self.hosts.down
            && !self.hosts.panel
            && self.naming_fleet.is_none()
            && !self.terminal_covered()
            && if local {
                self.connection.matches_clipboard_route(self.remote())
            } else {
                self.connection
                    .selection_allowed(self.remote(), skiff_host_api::Capability::session_groups())
            }
    }

    pub(crate) fn session_drag(
        &self,
        row: Stateful<Div>,
        session: &skiff_core::session::SessionInfo,
        from_tree: bool,
    ) -> Stateful<Div> {
        if !self.drag_allowed(false)
            || (from_tree && self.tree_selection.has_empty_groups()
                && self.tree_selection.contains(&session.id))
        {
            return row;
        }

        let id = &session.id;
        let ids = if from_tree && self.multi_row(id) {
            self.tree_selection.session_ids().to_vec()
        } else {
            vec![id.to_owned()]
        };
        let label = if ids.len() > 1 {
            i18n::tn("palette.sessions", ids.len(), &[])
        } else {
            self.task_title(session)
        };
        self.start_drag(row, ids, None, label, None)
    }

    pub(crate) fn group_drag(&self, row: Stateful<Div>, group: &Group) -> Stateful<Div> {
        if !self.drag_allowed(false) {
            return row;
        }
        self.start_drag(row, Vec::new(), Some(group.id.clone()), group.name.clone(), None)
    }

    pub(crate) fn region_header(
        &self,
        head: Stateful<Div>,
        session: &skiff_core::session::SessionInfo,
        regions: RegionDrag,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if self.maximized.is_some() || self.peek_on() || !self.drag_allowed(true) {
            return head;
        }
        let head = self.session_target(head, Target::Skipper(session.id.clone()), cx);
        // A split child has no independent position in this row. Its
        // header rejects swaps and cannot start a session drag.
        if regions.member(&session.id).is_none() {
            return head;
        }
        self.start_drag(
            head,
            vec![session.id.clone()],
            None,
            self.task_title(session),
            Some(regions),
        )
    }

    fn start_drag(
        &self,
        row: Stateful<Div>,
        ids: Vec<String>,
        group: Option<String>,
        name: String,
        regions: Option<RegionDrag>,
    ) -> Stateful<Div> {
        let tokens = self.tokens;
        let moving = Moving {
            regions,
            route: self.hosts.generation,
            client: std::sync::Arc::downgrade(&self.connection.client),
            ids,
            group,
            hover: Default::default(),
        };
        row.on_drag(moving, move |drag, offset, _, cx| {
            cx.new(|_| SessionGhost {
                name: name.clone(),
                hover: drag.hover.clone(),
                offset,
                tokens,
            })
        })
    }

    pub(crate) fn session_target<E: InteractiveElement>(
        &self,
        el: E,
        target: Target,
        cx: &Context<Self>,
    ) -> E {
        let route = self.hosts.generation;
        let over = target.clone();
        el.on_drag_move::<Moving>(cx.listener(move |v, e: &DragMoveEvent<Moving>, window, cx| {
            let drag = e.drag(cx);
            if route != drag.route || route != v.hosts.generation {
                return;
            }
            let mut hover = drag.hover.borrow_mut();
            if !e.bounds.contains(&e.event.position) {
                if hover.as_ref().is_some_and(|h| h.target == over) {
                    *hover = None;
                }
                return;
            }
            let mut h = Hover {
                target: over.clone(),
                bounds: e.bounds,
                preview: Some(e.bounds),
                label: None,
                refused: false,
                edge: hover
                    .as_ref()
                    .filter(|h| h.target == over)
                    .and_then(|h| h.edge.clone()),
            };
            if v.plan_move(drag, &mut h, e.event.position).is_none() {
                h.preview = None;
            } else if let (Some(regions), Target::Skipper(id)) = (&drag.regions, &over) {
                // Only the header accepts the swap. Its entire region moves.
                h.preview = regions.visible(regions.saved()).and_then(|layout| {
                    Some(region_bounds(&layout, regions.member(id)?, v.pane_bounds(window))?.1)
                });
            }
            *hover = Some(h);
        }))
        .on_drop(cx.listener(move |v, drag: &Moving, window, cx| {
            let Some(mut h) = drag.hover.borrow_mut().take() else {
                return;
            };
            if route != drag.route
                || route != v.hosts.generation
                || h.target != target
                || h.preview.is_none()
                || !h.bounds.contains(&window.mouse_position())
            {
                return;
            }
            // A release must still point to the previewed region and side.
            let edge = h.edge.clone();
            if let Some(edit) = v.plan_move(drag, &mut h, window.mouse_position()) {
                if drag.regions.is_some() && h.edge != edge {
                    return;
                }
                v.apply_move(edit, drag, cx);
                cx.notify();
            }
        }))
    }

    fn drag_group(&self, id: &str) -> Option<&Group> {
        self.connection.groups.iter().find(|g| g.id == id)
    }

    fn group_for_drag(&self, id: &str) -> Option<&Group> {
        self.connection.groups.iter().find(|g| {
            g.layout.sessions().iter().any(|s| s == id)
                && !(matches!(g.layout, Layout::Pane { .. })
                    && self
                        .find(id)
                        .is_some_and(|i| self.has_own_row(&self.screens[i].info)))
        })
    }

    fn drag_home(&self, id: &str) -> Option<crate::Place> {
        self.session_place(&self.screens[self.find(id)?].info)
    }

    fn plan_move(&self, drag: &Moving, h: &mut Hover, pos: Point<Pixels>) -> Option<Move> {
        if !self.drag_allowed(drag.regions.is_some())
            || !drag
                .client
                .ptr_eq(&std::sync::Arc::downgrade(&self.connection.client))
        {
            return None;
        }
        // Local rows can span projects. Never send their headers through
        // Tree placement, even if the group disappeared during the drag.
        if let Some(regions) = &drag.regions {
            if self.peek_on()
                || self.maximized.is_some()
                || self.skipper_regions().as_ref() != Some(regions)
            {
                return None;
            }
            return regions.plan(drag.ids.first()?, h, pos);
        }
        let target = h.target.clone();
        if let Some(source) = &drag.group {
            let Target::Group(other) = target else { return None };
            if source == &other
                || self.group_place(self.drag_group(source)?) != self.group_place(self.drag_group(&other)?)
            {
                return None;
            }
            let after = pos.y >= h.bounds.origin.y + h.bounds.size.height * 0.5;
            let mut order: Vec<_> = self.connection.groups.iter().map(|g| g.id.clone()).collect();
            let old = order.iter().position(|id| id == source)?;
            order.remove(old);
            let at = order.iter().position(|id| id == &other)? + usize::from(after);
            if old == at {
                return None;
            }
            order.insert(at, source.clone());
            let y = if after { h.bounds.bottom() } else { h.bounds.top() };
            h.preview = Some(Bounds::new(
                point(h.bounds.left(), y - px(1.)),
                size(h.bounds.size.width, px(2.)),
            ));
            return Some(Move::Order(order));
        }
        let ids = &drag.ids;
        let first = ids.first()?;
        if ids.iter().any(|id| self.find(id).is_none()) {
            return None;
        }
        let mut group = None;
        let mut pair = None;
        match target {
            Target::Out(path) => {
                let mut grouped = ids
                    .iter()
                    .filter(|id| self.group_for_drag(id).is_some())
                    .peekable();
                grouped.peek()?;
                for id in grouped {
                    let at = self.drag_home(id)?;
                    if self.projects[at.project].worktrees[at.worktree].path != path {
                        return None;
                    }
                }
                h.label = Some(i18n::tr("view.takeOut").into());
                return Some(Move::Out);
            }
            Target::Group(id) => group = Some(self.drag_group(&id)?),
            Target::Session(id) => {
                if let Some(g) = self.group_for_drag(&id) {
                    if ids.len() == 1 && id != *first && g.layout.sessions().contains(first) {
                        let mut next = g.layout.clone();
                        swap(&mut next, first, &id);
                        h.label = Some(i18n::tr("view.swap").into());
                        let focus = if self.group.as_ref() == Some(&g.id) {
                            self.active.clone().unwrap_or_else(|| first.clone())
                        } else {
                            first.clone()
                        };
                        return Some(Move::Layout(Some(g.clone()), next, focus, false));
                    }
                    group = Some(g);
                } else if !ids.contains(&id) {
                    pair = Some(id);
                } else {
                    return None;
                }
            }
            Target::Skipper(_) => return None,
            Target::Area if self.skipper_group_ids().is_some() => return None,
            Target::Area => {}
        }
        let home = if let Some(g) = group {
            self.group_place(g)
                .map(Some)
                .or_else(|| g.layout.sessions().iter().any(|s| !is_slot(s)).then_some(None))
        } else if let Some(id) = &pair {
            Some(self.drag_home(id))
        } else {
            let shown = self.shown_ids();
            let cell_id = self.shown_group().map(|g| &g.layout).and_then(|layout| {
                let (id, _) = cell(layout, h.bounds, pos);
                (!is_slot(id) && !ids.iter().any(|s| s == id)).then_some(id)
            });
            cell_id
                .or_else(|| shown.iter().find(|s| !ids.contains(s)).map(String::as_str))
                .map(|s| self.drag_home(s))
        };
        if let Some(home) = home
            && let Some(off) = ids.iter().find(|id| self.drag_home(id) != home)
        {
            h.refused = true;
            h.label = Some(match self.drag_home(off) {
                Some(p) => i18n::arg(
                    "view.runsIn",
                    "name",
                    crate::project::branch_name(&self.projects[p.project].worktrees[p.worktree]),
                ),
                None => i18n::tr("view.runsElsewhere").into(),
            });
            return None;
        }
        if let Some(g) = group {
            let mut next = g.layout.clone();
            let members = next.sessions();
            let mut new = ids.iter().filter(|id| !members.contains(id)).peekable();
            let focus = (**new.peek()?).clone();
            for id in new {
                let mut panes = next.sessions();
                if let Some(slot) = panes.iter().find(|s| is_slot(s)) {
                    replace(&mut next, slot, pane(id));
                } else if panes.len() == 2 {
                    replace(
                        &mut next,
                        &panes[1],
                        split(SplitDir::Col, pane(&panes[1]), pane(id)),
                    );
                } else if panes.len() < 4 {
                    panes.push(id.clone());
                    next = block(&panes);
                } else {
                    return h.full();
                }
            }
            h.label = Some(i18n::arg("select.addTo", "name", &g.name));
            return Some(Move::Layout(Some(g.clone()), next, focus, false));
        }
        if let Some(id) = pair {
            if ids.len() >= 4 {
                return h.full();
            }
            let mut all = vec![id];
            all.extend_from_slice(ids);
            h.label = Some(i18n::tr("select.newGroup").into());
            return Some(Move::Layout(None, block(&all), first.clone(), false));
        }
        self.area_move(ids, h, pos)
    }

    fn area_move(&self, ids: &[String], h: &mut Hover, pos: Point<Pixels>) -> Option<Move> {
        if self.peek_on() || ids.len() > 4 {
            return None;
        }
        let group = self.shown_group().filter(|g| {
            !matches!(&g.layout, Layout::Pane { session } if self.find(session).is_some_and(|i| self.has_own_row(&self.screens[i].info)))
        });
        let now = self
            .ledger_split()
            .or_else(|| self.shown_group().map(|g| g.layout.clone()))
            .or_else(|| self.active.as_deref().map(pane));
        let Some(now) = now else {
            return Some(if ids.len() == 1 {
                Move::Single(ids[0].clone())
            } else {
                Move::Layout(None, block(ids), ids[0].clone(), true)
            });
        };
        let mut base = now.clone();
        for id in ids {
            base = base.without(id)?;
        }
        if base.sessions().len() + ids.len() > 4 {
            return h.full();
        }
        let base = area_split(&now, base, ids, self.maximized.as_ref(), h, pos)?;
        different_shape(&now, &base)
            .then(|| Move::Layout(group.cloned(), base, ids[0].clone(), true))
    }

    fn apply_move(&mut self, edit: Move, drag: &Moving, cx: &mut Context<Self>) {
        let ids = drag.ids.as_slice();
        match edit {
            Move::Region(layout) => {
                if let Some(regions) = &drag.regions {
                    self.save_regions(regions, layout);
                }
            }
            Move::Single(id) => {
                self.tree_selection = Default::default();
                self.group = None;
                self.select(&id);
            }
            Move::Order(order) => {
                self.bg_client(
                    cx,
                    move |client| async move {
                        client.order_groups(order).await?;
                        client.list_groups().await
                    },
                    |v, result, _| match result {
                        Ok(groups) => v.connection.groups = groups,
                        Err(e) => v.error = Some(e.to_string()),
                    },
                );
            }
            Move::Out => {
                let focus = self
                    .shown_group()
                    .and_then(|g| ids.iter().find(|id| g.layout.sessions().contains(id)).cloned());
                self.queue_drop(ids, None, focus);
            }
            Move::Layout(group, layout, focus, area) => {
                let members = layout.sessions();
                let mut stay = false;
                if let Some(child) = self.ledger_split_child() {
                    if area
                        && let Some(sk) = self.shown_ids().into_iter().find(|id| *id != child)
                        && members.contains(&sk)
                    {
                        if let Some(other) = members.iter().find(|id| **id != sk && **id != child) {
                            self.show_child(other, *other == focus);
                        } else {
                            self.move_split(&sk, layout, &focus);
                        }
                        return;
                    }
                    if ids.contains(&child) {
                        self.ledger_close_pane(&child);
                        stay = !area && self.active.as_ref().is_some_and(|sk| !ids.contains(sk));
                    }
                }
                let mut group = group.unwrap_or_else(|| {
                    let mut name = members
                        .iter()
                        .take(3)
                        .map(|id| {
                            self.find(id)
                                .map(|i| Self::agent_name(&self.screens[i].info))
                                .unwrap_or_else(|| "session".into())
                        })
                        .collect::<Vec<_>>()
                        .join(" + ");
                    if members.len() > 3 {
                        name.push_str(" +1");
                    }
                    Group {
                        id: String::new(),
                        name,
                        layout: layout.clone(),
                        focus: None,
                        cwd: None,
                    }
                });
                group.layout = layout;
                group.focus = Some(focus.clone());
                let targets: Vec<_> = members.into_iter().filter(|s| !is_slot(s)).collect();
                self.queue_drop(&targets, Some(group), (!stay).then_some(focus));
            }
        }
    }
}

impl Hover {
    fn full(&mut self) -> Option<Move> {
        self.refused = true;
        self.label = Some(i18n::tr("view.full").into());
        None
    }
}

impl Workspace {
    /// A row drag changes the layout without taking the keys from the row.
    pub(crate) fn drop_focus(&mut self, group: Option<String>, id: String, cursor: Option<String>) {
        if self.current != cursor || self.find(&id).is_none() || !self.tree_selection.is_empty() {
            return;
        }
        if let Some(gid) = &group
            && !self
                .drag_group(gid)
                .is_some_and(|g| g.layout.sessions().contains(&id))
        {
            return;
        }
        self.group = group;
        self.select(&id);
    }
}

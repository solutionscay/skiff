//! The Changes and Files views of the Ledger panel. They follow the
//! worktree of the selected pane: the deepest worktree that holds the
//! active session's folder. With no pane, a worktree row or a project row
//! with one worktree in the tree gives the worktree. A plain folder has
//! Files only: no git read, no Changes.
//!
//! The lit row of a view owns the preview over the panes, as the current
//! row of the tree does. The tree's current row and the lit row are apart:
//! moving one does not move the other.
use crate::i18n;
use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
};

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use skiff_core::project::ProjectKind;

use super::{Stop, Tab, store, TAB_KEY};
use crate::{Keys, Workspace, peek::Preview};

/// The worktree the views show.
#[derive(Clone, PartialEq, Debug)]
pub struct WorkTarget {
    pub project: String,
    pub root: PathBuf,
    pub branch: String,
    /// The worktree has git: the Changes view shows.
    pub git: bool,
    /// The head shows the worktree picker: the Skippers view is on.
    pub picker: bool,
}

#[derive(Default)]
pub struct Work {
    /// The lit row of the Changes or Files view, by key.
    pub lit: Option<String>,
    /// The worktree of the last frame.
    pub target: Option<WorkTarget>,
    /// The row keys in the order the list last drew, and the folders that fold.
    pub rows: RefCell<Vec<String>>,
    /// The view `rows` was drawn for.
    pub drawn: std::cell::Cell<Option<Tab>>,
    /// Light the first row once the new view has drawn its rows.
    pub land: bool,
    pub foldable: RefCell<HashSet<String>>,
    pub scroll: ScrollHandle,
    /// A remote Host's diff text for the preview of this generation.
    pub diff: Option<RemoteDiff>,
    /// The worktree picked in the Skippers view: the project and the root.
    pub pick: Option<(String, PathBuf)>,
    /// Where the picker was drawn, for a press on it.
    pub picker_at: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
}

pub struct RemoteDiff {
    pub gen_id: u64,
    pub title: String,
    pub dir: String,
    /// `None` while the Host reads.
    pub text: Option<Result<skiff_host_api::HostDiff, String>>,
    pub scroll: ScrollHandle,
}

/// A row key of the Changes or Files view.
pub fn is_work_key(key: &str) -> bool {
    key.starts_with("change:") || key.starts_with("changes:") || key.starts_with("file:")
}

impl Tab {
    pub(crate) fn stop(self) -> Stop {
        match self {
            Tab::Tasks => Stop::Tasks,
            Tab::Schedules => Stop::Schedules,
            Tab::Changes => Stop::Changes,
            Tab::Files => Stop::Files,
        }
    }

    pub(crate) fn of_stop(stop: Stop) -> Option<Tab> {
        Some(match stop {
            Stop::Tasks => Tab::Tasks,
            Stop::Schedules => Tab::Schedules,
            Stop::Changes => Tab::Changes,
            Stop::Files => Tab::Files,
            _ => return None,
        })
    }

    pub(crate) fn work(self) -> bool {
        matches!(self, Tab::Changes | Tab::Files)
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Tab::Tasks => i18n::tr("ledger.tabTasks"),
            Tab::Schedules => i18n::tr("ledger.tabSchedules"),
            Tab::Changes => i18n::tr("menu.changes"),
            Tab::Files => i18n::tr("menu.files"),
        }
    }

    pub(crate) fn stored(self) -> &'static str {
        match self {
            Tab::Tasks => "tasks",
            Tab::Schedules => "schedules",
            Tab::Changes => "changes",
            Tab::Files => "files",
        }
    }

    pub(crate) fn from_stored(text: Option<&str>) -> Tab {
        match text {
            Some("schedules") => Tab::Schedules,
            Some("changes") => Tab::Changes,
            Some("files") => Tab::Files,
            _ => Tab::Tasks,
        }
    }
}

impl Workspace {
    // ---- The target ----

    /// The worktree of the selected pane, else the worktree that the tree
    /// names alone: a worktree row, or a project row with one worktree.
    pub(crate) fn work_target(&self) -> Option<WorkTarget> {
        let pane = self
            .active_index()
            .and_then(|i| self.session_place(&self.screens[i].info));
        // The Skippers view: the picked worktree of the pane's project.
        if self.skippers_view
            && let Some(pl) = pane
            && self.projects[pl.project].kind != ProjectKind::Folder
        {
            let wi = self.picked_worktree(pl.project, pl.worktree);
            let p = &self.projects[pl.project];
            let w = &p.worktrees[wi];
            return Some(WorkTarget {
                project: p.name.clone(),
                root: w.path.clone(),
                branch: crate::project::branch_name(w),
                git: true,
                picker: true,
            });
        }
        let place = pane
            .or_else(|| {
                let row = self.current.as_deref()?;
                if let Some(name) = row.strip_prefix("project:") {
                    let pi = self.projects.iter().position(|p| p.name == name)?;
                    return (self.projects[pi].worktrees.len() == 1).then_some(crate::Place {
                        project: pi,
                        worktree: 0,
                    });
                }
                self.projects.iter().enumerate().find_map(|(pi, p)| {
                    let wi = p.worktrees.iter().position(|w| w.path == Path::new(row))?;
                    Some(crate::Place {
                        project: pi,
                        worktree: wi,
                    })
                })
            })?;
        let p = &self.projects[place.project];
        let w = &p.worktrees[place.worktree];
        Some(WorkTarget {
            project: p.name.clone(),
            root: w.path.clone(),
            branch: crate::project::branch_name(w),
            git: p.kind != ProjectKind::Folder,
            picker: false,
        })
    }

    /// Each frame: a new worktree clears the old rows, and the preview a
    /// row of the views opened ends.
    pub(crate) fn work_settle(&mut self) {
        // A pane of another project ends the pick.
        let project = self
            .active_index()
            .and_then(|i| self.session_place(&self.screens[i].info))
            .map(|pl| self.projects[pl.project].name.clone());
        if self
            .ledger
            .work
            .pick
            .as_ref()
            .is_some_and(|(p, _)| project.is_some_and(|now| now != *p))
        {
            self.ledger.work.pick = None;
        }
        let target = self.work_target();
        if target.as_ref().map(|t| &t.root) == self.ledger.work.target.as_ref().map(|t| &t.root) {
            self.ledger.work.target = target;
            return;
        }
        self.ledger.work.target = target;
        self.ledger.work.lit = None;
        self.ledger.work.rows.borrow_mut().clear();
        self.ledger.work.foldable.borrow_mut().clear();
        self.ledger.work.scroll.set_offset(Default::default());
        if self.peek.as_ref().is_some_and(|p| is_work_key(&p.key)) {
            self.end_preview();
        }
        self.previews.borrow_mut().retain(|k, _| !is_work_key(k));
        self.ledger.work.diff = None;
    }

    /// The panel can show the view now.
    pub(crate) fn tab_ok(&self, tab: Tab) -> bool {
        match tab {
            Tab::Tasks => self.tasks_ok(),
            Tab::Schedules => self.tasks_ok() && self.ledger.has_schedules,
            Tab::Changes => self.ledger.work.target.as_ref().is_some_and(|t| t.git),
            // With no worktree, Files asks for a pane.
            Tab::Files => self.ledger.work.target.is_some() || !self.projects.is_empty(),
        }
    }

    /// The views on the rail, in order.
    pub(crate) fn rail_tabs(&self) -> Vec<Tab> {
        [Tab::Tasks, Tab::Schedules, Tab::Changes, Tab::Files]
            .into_iter()
            .filter(|t| self.tab_ok(*t))
            .collect()
    }

    /// The chosen view, else the first view the panel can show.
    pub(crate) fn settle_tab(&mut self) {
        let want = self.ledger.want;
        let tab = [want, Tab::Changes, Tab::Files, Tab::Tasks]
            .into_iter()
            .find(|t| self.tab_ok(*t))
            .unwrap_or(want);
        if tab != self.ledger.tab {
            self.ledger.tab = tab;
            self.ledger.lit = None;
            if self.ledger.stop.and_then(Tab::of_stop).is_some() {
                self.ledger.stop = Some(tab.stop());
            }
        }
    }

    /// Ctrl+Shift+G and Ctrl+Shift+H: the view opens and takes the keys.
    /// Nothing when the panel cannot show it.
    pub(crate) fn open_work(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.work_settle();
        if !self.ledger_shown() || !self.tab_ok(tab) {
            return;
        }
        self.set_tab(tab, cx);
        self.settle_tab();
        self.ledger_enter();
    }

    pub(crate) fn store_tab(&self, tab: Tab) {
        if !self.remote() {
            store::set(TAB_KEY, Some(tab.stored()));
        }
    }

    // ---- The lit row ----

    pub(crate) fn work_lit(&self, key: &str) -> bool {
        self.ledger.work.lit.as_deref() == Some(key)
    }

    /// The keyboard ring of the lit row.
    pub(crate) fn work_ringed(&self, key: &str) -> bool {
        self.kbd && self.keys == Keys::Ledger && self.ledger.stop.is_none() && self.work_lit(key)
    }

    /// What a screen reader gets of a row of the views.
    pub(crate) fn work_a11y<E: StatefulInteractiveElement>(
        &self,
        row: E,
        key: &str,
        name: impl Into<SharedString>,
        open: Option<bool>,
    ) -> E {
        let lit = self.work_lit(key);
        let row = row
            .role(gpui::Role::ListBoxOption)
            .aria_label(name)
            .aria_selected(lit);
        match open {
            Some(open) => row.aria_expanded(open),
            None => row,
        }
    }

    /// A click or a step lights the row. Its preview shows over the panes.
    pub(crate) fn work_pick(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input_blur(window, cx);
        window.focus(&self.focus, cx);
        self.keys = Keys::Ledger;
        self.kbd = false;
        self.ledger.stop = None;
        self.work_light(key, cx);
    }

    fn work_light(&mut self, key: &str, cx: &mut Context<Self>) {
        self.ledger.work.lit = Some(key.to_owned());
        if let Some(at) = self.ledger.work.rows.borrow().iter().position(|k| k == key) {
            self.ledger.work.scroll.scroll_to_item(at);
        }
        if self.previews.borrow().contains_key(key) {
            self.start_preview(Some(key.to_owned()), false, false, cx);
        } else if self.peek.as_ref().is_some_and(|p| is_work_key(&p.key)) {
            self.end_preview();
        }
    }

    /// A view that Ctrl+Shift+Up or Down showed lights its first row: now
    /// when its rows are ready, else at the frame that draws them.
    pub(crate) fn work_land(&mut self, cx: &mut Context<Self>) {
        if !self.ledger.work.land {
            return;
        }
        if self.keys != Keys::Ledger || !self.ledger.tab.work() || self.ledger.stop.is_some() {
            self.ledger.work.land = false;
            return;
        }
        if self.ledger.work.drawn.get() != Some(self.ledger.tab) {
            let _ = self.work_rows(cx);
        }
        if !self.ledger.work.rows.borrow().is_empty() {
            self.ledger.work.land = false;
            self.work_first();
        }
    }

    /// The lit row, else the first.
    pub(crate) fn work_first(&mut self) {
        let rows = self.ledger.work.rows.borrow();
        if self.ledger.work.lit.as_ref().is_some_and(|l| rows.contains(l)) {
            return;
        }
        let first = rows.first().cloned();
        drop(rows);
        self.ledger.work.lit = first;
    }

    fn work_step(&mut self, to: Step, cx: &mut Context<Self>) {
        let rows = self.ledger.work.rows.borrow().clone();
        if rows.is_empty() {
            return;
        }
        self.ledger.stop = None;
        let at = self
            .ledger
            .work
            .lit
            .as_ref()
            .and_then(|l| rows.iter().position(|k| k == l));
        let last = rows.len() - 1;
        let i = match (at, to) {
            (_, Step::First) | (None, _) => 0,
            (_, Step::Last) => last,
            (Some(i), Step::Up) => i.saturating_sub(1),
            (Some(i), Step::Down) => (i + 1).min(last),
        };
        let key = rows[i].clone();
        self.work_light(&key, cx);
    }

    /// Space, Left and Right on the lit folder: `open` sets it, none flips it.
    pub(crate) fn work_fold(&mut self, open: Option<bool>, cx: &mut Context<Self>) {
        let Some(row) = self.ledger.work.lit.clone() else {
            return;
        };
        if self.ledger.work.foldable.borrow().contains(&row) {
            self.files_toggle(&row, open, cx);
        }
    }

    /// The path of the lit row, and whether it is a file.
    pub(crate) fn work_row_path(&self) -> Option<(PathBuf, bool)> {
        if !self.ledger.tab.work() || !matches!(self.keys, Keys::Ledger | Keys::Peek) {
            return None;
        }
        let row = self.ledger.work.lit.as_deref()?;
        let path = row
            .strip_prefix("change:")
            .or_else(|| row.strip_prefix("file:"))?;
        let file = !self.ledger.work.foldable.borrow().contains(row)
            && (row.starts_with("change:")
                || !matches!(self.previews.borrow().get(row), Some(Preview::Folder(_))));
        Some((PathBuf::from(path), file))
    }

    /// The file of the lit row on this computer, for Shift+Enter.
    fn work_file(&self) -> Option<PathBuf> {
        let (path, file) = self.work_row_path()?;
        (file && !self.remote() && path.is_file()).then_some(path)
    }

    /// The Menu key and Shift+F10 on the lit row. False: no row is lit.
    pub(crate) fn work_menu_key(&mut self) -> bool {
        if self.keys != Keys::Ledger || !self.ledger.tab.work() {
            return false;
        }
        let Some(row) = self.ledger.work.lit.clone() else {
            return false;
        };
        let at = gpui::point(px(self.ledger.room.get().max(300.) - 40.), px(200.));
        let name = |p: &Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        if let Some(path) = row.strip_prefix("change:").map(PathBuf::from) {
            let gone = !self.remote() && !path.exists();
            self.change_menu(&name(&path), &row, &path, gone, at);
        } else if let Some((path, file)) = self.work_row_path() {
            if file {
                self.file_menu(&name(&path), &path, true, at);
            } else {
                self.folder_menu(&name(&path), &path, true, at);
            }
        }
        true
    }

    // ---- Keys ----

    /// A plain key on the lit row of a view: the arrows step and fold,
    /// Enter goes into the preview, Shift+Enter opens the file, Esc closes
    /// the preview and then leaves the panel.
    pub(crate) fn work_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        match key {
            "enter" if shift => {
                if let Some(path) = self.work_file() {
                    self.open_path(path, cx);
                }
            }
            _ if shift => return false,
            "down" => self.work_step(Step::Down, cx),
            "up" => self.work_step(Step::Up, cx),
            "home" => self.work_step(Step::First, cx),
            "end" => self.work_step(Step::Last, cx),
            "right" => self.work_fold(Some(true), cx),
            "left" => self.work_fold(Some(false), cx),
            "space" => self.work_fold(None, cx),
            "enter" => {
                let lit = self.ledger.work.lit.clone();
                let owns = lit.is_some() && self.peek.as_ref().map(|p| &p.key) == lit.as_ref();
                if owns {
                    self.enter_preview(cx);
                } else if lit.as_ref().is_some_and(|l| self.previews.borrow().contains_key(l)) {
                    self.start_preview(lit, true, false, cx);
                } else {
                    self.work_fold(None, cx);
                }
            }
            "escape" if self.peek_on() && self.peek.as_ref().is_some_and(|p| is_work_key(&p.key)) => {
                self.close_preview();
            }
            "escape" => self.ledger_leave(),
            _ => {}
        }
        true
    }

    /// Ctrl+Shift+Up and Down in a diff preview that does not take the
    /// keys: the previous or next changed file of the same worktree, in the
    /// order of the Changes view. It stops at each end. The view's lit row
    /// follows. False: the key keeps its meaning.
    pub(crate) fn diff_step(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.peek.as_ref().filter(|p| !p.closed) else {
            return false;
        };
        if !p.key.starts_with("change:")
            || p.tool.as_ref().is_some_and(|t| t.interactive && !t.exited)
        {
            return false;
        }
        let Some(Preview::Diff {
            wt,
            branch,
            file: Some(file),
            ..
        }) = self.previews.borrow().get(&p.key).cloned()
        else {
            return false;
        };
        let Some(list) = self.changes.get(&wt) else {
            return true;
        };
        let Some(at) = list.files.iter().position(|c| c.path == file) else {
            return true;
        };
        let to = if down { at.checked_add(1) } else { at.checked_sub(1) };
        let Some(next) = to.and_then(|to| list.files.get(to)) else {
            return true;
        };
        let key = crate::changes::file_key(&wt, &next.path);
        self.previews.borrow_mut().insert(
            key.clone(),
            Preview::Diff {
                base: list.base.clone(),
                file: Some(next.path.clone()),
                wt: wt.clone(),
                branch,
                wait: false,
            },
        );
        if self.ledger.work.target.as_ref().is_some_and(|w| w.root == wt) {
            self.ledger.work.lit = Some(key.clone());
            if let Some(at) = self.ledger.work.rows.borrow().iter().position(|k| *k == key) {
                self.ledger.work.scroll.scroll_to_item(at);
            }
        }
        self.start_preview(Some(key), true, false, cx);
        true
    }

    /// Where the keys go when a preview over the panes closes.
    pub(crate) fn keys_after_peek(&self, key: &str) -> Keys {
        if is_work_key(key) && self.ledger_shown() && self.ledger.tab.work() {
            Keys::Ledger
        } else {
            Keys::Tree
        }
    }

    // ---- The view ----

    /// The head of the Changes and Files views: the view's word, the branch
    /// or folder, and its controls.
    pub(crate) fn work_head(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let tab = self.ledger.tab;
        let target = self.ledger.work.target.as_ref();
        let place = target.map(|w| {
            if tab == Tab::Changes {
                w.branch.clone()
            } else {
                crate::base_name(&w.root)
            }
        });
        let mut head = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(16.))
            .pr(px(6.))
            .text_size(px(13.))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
                    .child(tab.word()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family("JetBrains Mono")
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    // The picker's row names the worktree.
                    .children(place.filter(|_| !target.is_some_and(|w| w.picker))),
            );
        let Some(w) = target else {
            return head.into_any_element();
        };
        let picker = w.picker;
        if tab == Tab::Changes {
            if let Some((add, del)) = self.changes_total(&w.root) {
                let quiet = |ink: u32| rgb(crate::theme::mix(ink, t.item, 0.35));
                head = head.child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(4.))
                        .font_family("JetBrains Mono")
                        .text_size(px(11.))
                        .child(div().text_color(quiet(t.ok)).child(format!("+{add}")))
                        .child(div().text_color(quiet(t.error)).child(format!("−{del}"))),
                );
            }
        }
        let head =
            head.child(self.work_button(Stop::Refresh, "schedule-refresh-cw", i18n::tr("menu.refresh"), cx));
        if !picker {
            return head.into_any_element();
        }
        // The picker has its own row under the title, the panel's full width.
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .h(px(36.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .pb(px(6.))
                    .child(self.worktree_picker(cx)),
            )
            .into_any_element()
    }

    fn work_button(
        &self,
        stop: Stop,
        icon: &'static str,
        words: &'static str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = "lg-refresh";
        let t = self.tokens;
        let button = self
            .icon_btn(id, icon, words, 14., (24., 24.))
            .w(px(28.))
            .h(px(28.))
            .when(self.kbd && self.stop_on(stop), |d| d.border_1().border_color(rgb(t.text_3)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.kbd = false;
                this.ledger_press(stop, window, cx);
                cx.notify();
            }));
        self.tip(button, words).into_any_element()
    }

    /// A head control: Refresh.
    pub(crate) fn work_press(&mut self, stop: Stop, cx: &mut Context<Self>) {
        let Some(w) = self.ledger.work.target.clone() else {
            return;
        };
        match stop {
            Stop::Refresh if self.ledger.tab == Tab::Changes => {
                self.changes_stale.borrow_mut().insert(w.root);
            }
            Stop::Refresh => self.refresh_folder(&w.root, &w.root, cx),
            _ => {}
        }
    }

    /// The list of the Changes or Files view, with a note when it has no rows.
    pub(crate) fn work_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.ledger.work.rows.borrow_mut().clear();
        self.ledger.work.drawn.set(Some(self.ledger.tab));
        self.ledger.work.foldable.borrow_mut().clear();
        let Some(w) = self.ledger.work.target.clone() else {
            return vec![self.ledger_note(i18n::local(
                "Select a pane.",
                "Selecciona un panel.",
                "请选择一个窗格。",
            ))];
        };
        match self.ledger.tab {
            Tab::Changes => match self.changes_view_rows(&w.root, &w.branch, cx) {
                None => vec![self.ledger_note("…")],
                Some(rows) if rows.is_empty() => vec![self.ledger_note(i18n::local(
                    "No changes",
                    "Sin cambios",
                    "没有更改",
                ))],
                Some(rows) => rows,
            },
            _ => self.files_view_rows(&w.root, cx),
        }
    }

    /// The rows' listbox: the lit row is its active descendant.
    pub(crate) fn work_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.work_rows(cx);
        let active = self
            .ledger
            .work
            .lit
            .as_ref()
            .and_then(|l| self.ledger.work.rows.borrow().iter().position(|k| k == l));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("lg-work")
                    .role(gpui::Role::ListBox)
                    .aria_label(self.ledger.tab.word())
                    .when_some(active, |d, index| {
                        d.a11y_synthetic_children(move |builder| {
                            let list = builder.parent_node();
                            if let Some(&row) = list.children().get(index) {
                                list.set_active_descendant(row);
                            }
                        })
                    })
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.ledger.work.scroll)
                    .pb(px(10.))
                    .children(rows),
            )
            .child(self.overlay_scrollbar(&self.ledger.work.scroll))
            .into_any_element()
    }
}

impl Workspace {
    // ---- The remote diff ----

    /// A diff on a remote Host: the Host's git gives the text, and the
    /// preview shows it. No remote path goes to a local tool.
    pub(crate) fn remote_diff(
        &mut self,
        wt: PathBuf,
        file: Option<String>,
        title: String,
        branch: String,
        cx: &mut Context<Self>,
    ) {
        let gen_id = self.peek_gen;
        self.ledger.work.diff = Some(RemoteDiff {
            gen_id,
            title,
            dir: branch,
            text: None,
            scroll: ScrollHandle::new(),
        });
        let source = self.connection.data.clone();
        let c = source.clone();
        self.read_from_source(
            cx,
            source,
            async move {
                let c = c.ok_or(i18n::tr("gpui.filesUnavailable"))?;
                skiff_client::host::data::git_diff(&c, &wt.to_string_lossy(), file.as_deref())
                    .await
                    .map_err(skiff_client::host::data::message)
            },
            move |this, read, cx| {
                if let Some(d) = &mut this.ledger.work.diff
                    && d.gen_id == gen_id
                {
                    d.text = Some(read);
                    cx.notify();
                }
            },
        );
    }

    /// The remote diff of preview `gen_id`: its title, its branch and its body.
    pub(crate) fn remote_diff_view(
        &self,
        gen_id: u64,
        _cx: &Context<Self>,
    ) -> Option<(String, String, AnyElement)> {
        let d = self.ledger.work.diff.as_ref().filter(|d| d.gen_id == gen_id)?;
        let t = self.tokens;
        let note = |text: String, error: bool| {
            div()
                .py(px(4.))
                .text_size(px(12.))
                .text_color(rgb(if error { t.error_text } else { t.text_2 }))
                .child(text)
        };
        let mut body = div()
            .id(SharedString::from(format!("remote-diff:{}:{gen_id}", self.hosts.generation)))
            .size_full()
            .overflow_scroll()
            .track_scroll(&d.scroll)
            .py(px(8.))
            .px(px(16.));
        match &d.text {
            None => body = body.child(note("…".into(), false)),
            Some(Err(e)) => body = body.child(note(e.clone(), true)),
            Some(Ok(diff)) => {
                if diff.untracked {
                    body = body.child(note(
                        i18n::local(
                            "Untracked file: compared with an empty file.",
                            "Archivo sin seguimiento: se compara con un archivo vacío.",
                            "未跟踪的文件：与空文件比较。",
                        )
                        .into(),
                        false,
                    ));
                }
                if diff.text.is_empty() {
                    body = body.child(note(
                        i18n::local("No changes", "Sin cambios", "没有更改").into(),
                        false,
                    ));
                }
                let lines = div()
                    .mt(px(4.))
                    .flex()
                    .flex_col()
                    .font_family("JetBrains Mono")
                    .text_size(px(13.))
                    .line_height(px(18.2))
                    .whitespace_nowrap()
                    .children(diff_runs(&diff.text).into_iter().map(|(kind, text)| {
                        let ink = match kind {
                            Line::Added => t.ok,
                            Line::Removed => t.error,
                            Line::Meta => t.text_3,
                            Line::Context => t.text_2,
                        };
                        div().text_color(rgb(ink)).child(text)
                    }));
                body = body.child(lines);
                if diff.truncated {
                    body = body.child(note(
                        i18n::fill(i18n::tr("view.fileLong"), &[("kib", "512")]),
                        false,
                    ));
                }
            }
        }
        let frame = div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(body)
            .child(self.overlay_scrollbar_on(&d.scroll, gpui::base::ScrollbarAxis::Both));
        Some((d.title.clone(), d.dir.clone(), frame.into_any_element()))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Line {
    Added,
    Removed,
    Meta,
    Context,
}

/// Unified diff text in runs of lines of one kind, tabs as four spaces.
/// One element for each run keeps a long diff cheap to draw.
fn diff_runs(text: &str) -> Vec<(Line, String)> {
    let mut runs: Vec<(Line, String)> = Vec::new();
    let mut in_hunk = false;
    for line in text.lines() {
        let kind = if line.starts_with("@@") {
            in_hunk = true;
            Line::Meta
        } else if line.starts_with("diff ") {
            in_hunk = false;
            Line::Meta
        } else if !in_hunk {
            Line::Meta
        } else if line.starts_with('+') {
            Line::Added
        } else if line.starts_with('-') {
            Line::Removed
        } else {
            Line::Context
        };
        let line = line.replace('\t', "    ");
        match runs.last_mut() {
            Some((k, run)) if *k == kind => {
                run.push('\n');
                run.push_str(&line);
            }
            _ => runs.push((kind, line)),
        }
    }
    runs
}

#[derive(Clone, Copy)]
enum Step {
    Up,
    Down,
    First,
    Last,
}

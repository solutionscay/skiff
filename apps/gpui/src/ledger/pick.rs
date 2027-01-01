//! The worktree picker of the Changes and Files views. In the Skippers
//! view a Skipper's pane runs in the main checkout, so the views follow a
//! worktree that the person picks from the pane's project. Before a pick,
//! the views show the worktree whose changes changed last, else the pane's
//! own. A pick stays until the next pick or a pane of another project.
//!
//! Each worktree's count comes from the same reads as the Changes view,
//! under the same read limits. A read that failed gives no count.
use crate::i18n;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, Bounds, Context, IntoElement, ParentElement, Pixels, Point, Styled, canvas, div,
    px,
};

use super::Tab;
use crate::{
    Workspace,
    inputs::{Inline, OptionRow},
    project::branch_name,
};

/// The field of the picker.
pub(crate) const K_WORKTREE: &str = "lg.worktree";

/// A worktree's changed files and its added and removed lines.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Count {
    pub files: usize,
    pub added: u32,
    pub removed: u32,
}

impl Count {
    /// "3 files +12 −4", in the words of the app's language.
    pub fn words(self) -> String {
        let files = if self.files == 1 {
            i18n::local("1 file", "1 archivo", "1 个文件").to_owned()
        } else {
            i18n::fill(
                i18n::local("{count} files", "{count} archivos", "{count} 个文件"),
                &[("count", &self.files.to_string())],
            )
        };
        format!("{files} +{} −{}", self.added, self.removed)
    }
}

impl Workspace {
    /// The count of a worktree's changes. `None`: not read yet, or the read failed.
    pub(crate) fn change_count(&self, wt: &Path) -> Option<Count> {
        if self.changes_failed.contains(wt) {
            return None;
        }
        let c = self.changes.get(wt)?;
        Some(c.files.iter().fold(
            Count {
                files: c.files.len(),
                added: 0,
                removed: 0,
            },
            |n, f| Count {
                added: n.added + f.added.unwrap_or(0),
                removed: n.removed + f.removed.unwrap_or(0),
                ..n
            },
        ))
    }

    /// The changed files of every worktree of the target's project, the
    /// worktrees that gave a count only. `None`: none has changes.
    pub(crate) fn project_changes(&self) -> Option<usize> {
        let w = self.ledger.work.target.as_ref().filter(|w| w.git)?;
        let p = self.projects.iter().find(|p| p.name == w.project)?;
        let total: usize = p
            .worktrees
            .iter()
            .filter_map(|w| self.change_count(&w.path))
            .map(|c| c.files)
            .sum();
        (total > 0).then_some(total)
    }

    /// Reads the counts of every worktree of the target's project that has
    /// none yet. The reads run off the window's thread, a few at a time.
    pub(crate) fn read_project_counts(&self, cx: &mut Context<Self>) {
        let Some(w) = self.ledger.work.target.as_ref().filter(|w| w.git) else {
            return;
        };
        let Some(p) = self.projects.iter().find(|p| p.name == w.project) else {
            return;
        };
        let paths: Vec<PathBuf> = p.worktrees.iter().map(|w| w.path.clone()).collect();
        for path in paths {
            let _ = self.changes_of(&path, cx);
        }
    }

    /// The worktree the views show in the Skippers view: the pick for this
    /// project, else the worktree whose changes changed last, else `own`.
    pub(crate) fn picked_worktree(&self, pi: usize, own: usize) -> usize {
        let p = &self.projects[pi];
        if let Some((project, root)) = &self.ledger.work.pick
            && *project == p.name
            && let Some(wi) = p.worktrees.iter().position(|w| w.path == *root)
        {
            return wi;
        }
        p.worktrees
            .iter()
            .enumerate()
            .filter(|(_, w)| self.change_count(&w.path).is_some_and(|c| c.files > 0))
            // A tie goes to the pane's own worktree, then to the first in the list.
            .max_by_key(|(wi, w)| {
                (
                    self.changes_when.get(&w.path).copied(),
                    *wi == own,
                    std::cmp::Reverse(*wi),
                )
            })
            .map_or(own, |(wi, _)| wi)
    }

    /// Each frame: the picker's field has the target's branch while the
    /// picker shows, and goes when it does not.
    pub(crate) fn sync_worktree_field(&mut self) {
        let shown = self.ledger_shown()
            && self.ledger.tab.work()
            && self.ledger.work.target.as_ref().is_some_and(|w| w.picker);
        if shown {
            let branch = self.worktree_value();
            self.input_set(K_WORKTREE, &branch, false);
        } else if self.inputs.contains_key(K_WORKTREE) {
            if self.input_focused(K_WORKTREE) {
                self.input_focus = None;
            }
            self.input_drop(K_WORKTREE);
        }
    }

    /// The branch of the worktree the views show.
    pub(crate) fn worktree_value(&self) -> String {
        self.ledger
            .work
            .target
            .as_ref()
            .map(|w| w.branch.clone())
            .unwrap_or_default()
    }

    /// The picker's rows: every worktree of the project, the ones with
    /// changes first, the latest change first. A worktree with no count
    /// shows its folder only.
    pub(crate) fn worktree_options(&self) -> Vec<OptionRow> {
        let Some(w) = self.ledger.work.target.as_ref() else {
            return Vec::new();
        };
        let Some(p) = self.projects.iter().find(|p| p.name == w.project) else {
            return Vec::new();
        };
        let mut rows: Vec<(bool, Option<std::time::SystemTime>, usize, OptionRow)> = p
            .worktrees
            .iter()
            .enumerate()
            .map(|(i, wt)| {
                let count = self.change_count(&wt.path);
                let folder = crate::base_name(&wt.path);
                let hint = match count {
                    Some(c) if c.files > 0 => format!("{folder}  {}", c.words()),
                    _ => folder,
                };
                let changed = count.is_some_and(|c| c.files > 0);
                let row = OptionRow {
                    label: branch_name(wt),
                    value: wt.path.display().to_string(),
                    hint,
                    selected: wt.path == w.root,
                    ..OptionRow::default()
                };
                (changed, self.changes_when.get(&wt.path).copied(), i, row)
            })
            .collect();
        rows.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| if a.0 { b.1.cmp(&a.1) } else { std::cmp::Ordering::Equal })
                .then_with(|| a.2.cmp(&b.2))
        });
        rows.into_iter().map(|r| r.3).collect()
    }

    /// A row of the picker: the views follow that worktree until the next
    /// pick or a pane of another project.
    pub(crate) fn pick_worktree(&mut self, value: &str) {
        let Some(w) = self.ledger.work.target.as_ref() else {
            return;
        };
        self.ledger.work.pick = Some((w.project.clone(), PathBuf::from(value)));
        self.work_settle();
        let branch = self.worktree_value();
        self.input_put(K_WORKTREE, &branch);
    }

    /// A press at `at` is on the picker.
    pub(crate) fn worktree_picker_contains(&self, at: Point<Pixels>) -> bool {
        self.ledger.work.picker_at.get().contains(&at)
    }

    /// The picker in the head of the Changes and Files views.
    pub(crate) fn worktree_picker(&self, cx: &Context<Self>) -> AnyElement {
        let at = self.ledger.work.picker_at.clone();
        let inline = Inline {
            lead: None,
            mark: None,
            width: (self.ledger_panel_width() - 64.).max(240.),
            front: true,
        };
        div()
            .relative()
            .flex_1()
            .min_w(px(96.))
            .h(px(28.))
            .child(
                canvas(move |b: Bounds<Pixels>, _, _| at.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(self.inline_choice(
                K_WORKTREE,
                &self.worktree_value(),
                i18n::local("Filter worktrees", "Filtrar worktrees", "筛选 worktree"),
                inline,
                cx,
            ))
            .into_any_element()
    }

    /// The Changes view's rail badge: the changed files of the project.
    pub(crate) fn rail_badge(&self, tab: Tab) -> Option<usize> {
        (tab == Tab::Changes).then(|| self.project_changes()).flatten()
    }
}

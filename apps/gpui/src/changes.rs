//! The Changes view of the Ledger panel: the files changed since the branch
//! left the default branch, or the uncommitted files on the default branch.
//! `workspace/changes.ts` of the desktop app.
use crate::i18n;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px, relative, rgb,
};
use skiff_client::host::HostConnection;
use skiff_core::git::{Change, Changes};

use crate::{
    Workspace,
    peek::Preview,
    theme::mix,
    ui::{Act, Entry, Item, item},
};

const ROW: f32 = 26.;

/// The key of a worktree's whole diff, and of one changed file's row.
pub fn head_key(wt: &Path) -> String {
    format!("changes:{}", wt.display())
}

fn file_key(wt: &Path, rel: &str) -> String {
    format!("change:{}/{rel}", wt.display())
}

// Count whole path components within this worktree, including the filename.
fn suffix_counts(files: &[Change]) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for file in files {
        let mut suffix = file.path.as_str();
        loop {
            *counts.entry(suffix).or_default() += 1;
            let Some((_, rest)) = suffix.split_once('/') else {
                break;
            };
            suffix = rest;
        }
    }
    counts
}

fn change_suffix(path: &str, counts: &HashMap<&str, usize>) -> String {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    if counts[name] == 1 {
        return String::new();
    }
    if dir.is_empty() {
        return ".".into();
    }
    for start in dir.rmatch_indices('/').map(|(i, _)| i + 1).chain([0]) {
        if counts[&path[start..]] == 1 {
            return dir[start..].to_owned();
        }
    }
    // The whole path is a suffix of a longer one.
    format!("./{dir}")
}

// Limit Git across worktrees and windows. A slow SSH forward must leave
// capacity for local reads.
static LOCAL_READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
static REMOTE_READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

/// The newest change time of the files that are on disk.
fn newest(dir: &Path, list: &Changes) -> Option<SystemTime> {
    list.files
        .iter()
        .filter_map(|f| std::fs::symlink_metadata(dir.join(&f.path)).ok()?.modified().ok())
        .max()
}

/// A worktree's changes, and on this computer the newest change time.
async fn load_changes(
    dir: PathBuf,
    source: Option<Arc<HostConnection>>,
) -> Option<(Changes, Option<SystemTime>)> {
    let Some(c) = source else {
        let permit = LOCAL_READS.acquire().await.ok()?;
        return tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let list = skiff_core::git::changes(&dir).ok()?;
            let when = newest(&dir, &list);
            Some((list, when))
        })
        .await
        .ok()?;
    };
    let _permit = REMOTE_READS.acquire().await.ok()?;
    if c.is_closed() {
        return None;
    }
    let list = skiff_client::host::data::git_changes(&c, &dir.to_string_lossy())
        .await
        .ok()?;
    Some((Changes {
        base: list.base,
        files: list
            .changes
            .into_iter()
            .map(|f| {
                use skiff_host_api::ChangeStatus;
                skiff_core::git::Change {
                    path: f.path,
                    status: match f.status {
                        ChangeStatus::M => 'M',
                        ChangeStatus::A => 'A',
                        ChangeStatus::D => 'D',
                        ChangeStatus::U => 'U',
                    },
                    added: f.added,
                    removed: f.removed,
                    committed: f.committed,
                }
            })
            .collect(),
    }, None))
}

impl Workspace {
    /// Keep the last rows visible during a refresh.
    pub fn changes_of(&self, wt: &Path, cx: &mut Context<Self>) -> Option<&Changes> {
        if !self.changes.contains_key(wt) || self.changes_stale.borrow().contains(wt) {
            self.read_changes(wt, cx);
        }
        self.changes.get(wt)
    }

    fn read_changes(&self, wt: &Path, cx: &mut Context<Self>) {
        if self.hosts.down || self.changes_asked.borrow().contains(wt) {
            return;
        }
        let source = if self.remote() {
            let Some(c) = self.connection.data.as_ref().filter(|c| !c.is_closed()) else {
                return;
            };
            Some(c.clone())
        } else {
            None
        };

        // Only the read that starts consumes the mark. All later marks
        // coalesce into one follow-up, even before the first result.
        let route = self.hosts.generation;
        let path = wt.to_owned();
        self.changes_asked.borrow_mut().insert(path.clone());
        self.changes_stale.borrow_mut().remove(wt);
        let task = self.rt.spawn(load_changes(path.clone(), source.clone()));
        cx.spawn(async move |this, cx| {
            let list = task.await.ok().flatten();
            let _ = this.update(cx, |view, cx| {
                view.with_host(route, |view| {
                    view.finish_changes(path, source, list, cx);
                });
            });
        })
        .detach();
    }

    fn finish_changes(
        &mut self,
        path: PathBuf,
        source: Option<Arc<HostConnection>>,
        list: Option<(Changes, Option<SystemTime>)>,
        cx: &mut Context<Self>,
    ) {
        // Data replacement clears outstanding reads. A new forward may
        // already own this path, even on the same Host generation.
        if let Some(old) = &source
            && !self
                .connection
                .data
                .as_ref()
                .is_some_and(|now| Arc::ptr_eq(now, old))
        {
            return;
        }
        if !self.changes_asked.borrow_mut().remove(&path) {
            return;
        }
        if self.hosts.down || !self.connection.same_data(&source) {
            self.changes_stale.borrow_mut().insert(path);
            return;
        }
        if self.changes_stale.borrow().contains(&path) {
            self.read_changes(&path, cx);
            return;
        }
        // Cache an empty first failure until the next refresh.
        // A failed remote request keeps the last good rows. Neither gives a count.
        if list.is_none() {
            self.changes_failed.insert(path.clone());
        }
        if let Some((list, when)) = list {
            self.changes_failed.remove(&path);
            match when {
                Some(when) => {
                    self.changes_when.insert(path.clone(), when);
                }
                // A Host gives no times: the read that sees a new list dates it.
                None if !list.files.is_empty()
                    && self.changes.get(&path).is_none_or(|old| old.files != list.files) =>
                {
                    self.changes_when.insert(path.clone(), SystemTime::now());
                }
                None => {}
            }
            self.changes.insert(path, list);
        } else if source.is_none() || !self.changes.contains_key(&path) {
            self.changes.insert(
                path,
                Changes {
                    base: None,
                    files: Vec::new(),
                },
            );
        } else {
            return;
        }
        cx.notify();
    }

    /// Refresh visible cached rows on demand and repeat outstanding reads once.
    pub fn changes_reload(&mut self) {
        let stale = self.changes_stale.get_mut();
        stale.extend(self.changes.keys().cloned());
        stale.extend(self.changes_asked.get_mut().iter().cloned());
    }

    /// The rows of the Changes view for worktree `wt`. `None`: not read yet.
    pub fn changes_view_rows(
        &self,
        wt: &Path,
        branch: &str,
        cx: &mut Context<Self>,
    ) -> Option<Vec<AnyElement>> {
        let list = self.changes_of(wt, cx)?;
        // Review all changes runs the whole diff from the head of the view.
        self.previews.borrow_mut().insert(
            head_key(wt),
            Preview::Diff {
                wt: wt.to_owned(),
                branch: branch.to_owned(),
                base: list.base.clone(),
                file: None,
                wait: true,
            },
        );
        let counts = suffix_counts(&list.files);
        Some(
            list.files
                .iter()
                .map(|c| {
                    let suffix = change_suffix(&c.path, &counts);
                    self.change_row(wt, branch, c, list.base.clone(), suffix, cx)
                })
                .collect(),
        )
    }

    /// The added and removed lines of every change in the worktree.
    pub fn changes_total(&self, wt: &Path) -> Option<(u32, u32)> {
        let c = self.changes.get(wt).filter(|c| !c.files.is_empty())?;
        Some(c.files.iter().fold((0, 0), |(add, del), f| {
            (add + f.added.unwrap_or(0), del + f.removed.unwrap_or(0))
        }))
    }

    fn change_row(
        &self,
        wt: &Path,
        branch: &str,
        c: &Change,
        base: Option<String>,
        suffix: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let key = file_key(wt, &c.path);
        let current = self.work_lit(&key);
        self.ledger.work.rows.borrow_mut().push(key.clone());
        // The row's diff shows while it is lit.
        self.previews.borrow_mut().insert(
            key.clone(),
            Preview::Diff {
                wt: wt.to_owned(),
                branch: branch.to_owned(),
                base,
                file: Some(c.path.clone()),
                wait: false,
            },
        );
        let ringed = self.work_ringed(&key);
        let (dir, name) = c.path.rsplit_once('/').unwrap_or(("", &c.path));
        // A colored letter is an uncommitted edit. A committed change settles to grey.
        let letter = if c.committed {
            t.text_dim
        } else {
            match c.status {
                'M' => t.waiting,
                'A' => t.ok,
                'D' | 'U' => t.error,
                _ => t.text_dim,
            }
        };
        let quiet = |ink: u32| rgb(mix(ink, t.bg_panel, 0.35));
        let counts = div()
            .flex_none()
            .flex()
            .gap(px(4.))
            .font_family("JetBrains Mono")
            .text_size(px(11.))
            .text_color(rgb(t.text_dim));
        let counts = match (c.added, c.removed) {
            (None, _) => counts.child(i18n::local("bin", "bin", "二进制")),
            (Some(add), del) => counts
                .when(add > 0, |d| {
                    d.child(div().text_color(quiet(t.ok)).child(format!("+{add}")))
                })
                .when(del.unwrap_or(0) > 0, |d| {
                    d.child(
                        div()
                            .text_color(quiet(t.error))
                            .child(format!("−{}", del.unwrap_or(0))),
                    )
                }),
        };
        let pad = 16.;
        let path = wt.join(&c.path);
        let (k, menu_name) = (key.clone(), name.to_owned());
        let gone = c.status == 'D';
        let (menu_key, open_path) = (key.clone(), path.clone());
        let group = SharedString::from(key);
        let folder = |text: &str| {
            div()
                .min_w_0()
                .truncate()
                .text_ellipsis_start()
                .text_size(px(11.))
                .text_color(rgb(t.text_dim))
                .child(text.to_owned())
        };
        let tail = suffix.find('/').map(|i| &suffix[i..]);
        let label = |parent: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(rgb(t.text_2))
                        .when(gone, |d| d.line_through())
                        .child(name.to_owned()),
                )
                .when(!parent.is_empty(), |d| {
                    // Let a long shared tail shrink separately from the distinguishing component.
                    let part = |text: &str| folder(text).flex_none().max_w(relative(0.58));
                    if let Some(tail) = tail {
                        d.child(
                            div()
                                .flex()
                                .min_w_0()
                                .flex_none()
                                .max_w(relative(0.58))
                                .child(part(&parent[..parent.len() - tail.len()]))
                                .child(folder(tail)),
                        )
                    } else {
                        d.child(part(parent))
                    }
                })
        };
        let full = if suffix == "." || suffix.starts_with("./") {
            suffix.as_str()
        } else {
            dir
        };
        let content = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center();
        let content = if current || full == suffix {
            content.child(label(full).w_full())
        } else {
            content
                .child(
                    label(&suffix)
                        .w_full()
                        .group_hover(group.clone(), |s| s.invisible()),
                )
                .child(
                    label(full)
                        .absolute()
                        .inset_0()
                        .invisible()
                        .group_hover(group.clone(), |s| s.visible()),
                )
        };
        div()
            .id(group.clone())
            .group(group)
            .map(|d| self.work_a11y(d, &menu_key, c.path.clone(), None))
            .h(px(ROW))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(pad))
            .pr(px(12.))
            .cursor_pointer()
            .when(current, |d| {
                d.bg(t.row_sel())
                    .border_l_2()
                    .border_color(rgb(t.sel_bar))
                    .pl(px(pad - 2.))
            })
            .when(ringed, |d| d.border_t_1().border_b_1())
            .when(!current, |d| d.hover(|s| s.bg(t.hover())))
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(letter))
                    .child(c.status.to_string()),
            )
            .child(content)
            .child(counts)
            .on_mouse_down(MouseButton::Right, {
                let row = k.clone();
                let path = path.clone();
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.work_pick(&row, window, cx);
                    this.change_menu(&menu_name, &menu_key, &path, gone, e.position);
                    cx.notify();
                })
            })
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                this.work_pick(&k, window, cx);
                // A double-click opens the file itself.
                if !gone && e.click_count() >= 2 && !this.remote() {
                    this.open_path(open_path.clone(), cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// A right-click on a changed file's row.
    pub(crate) fn change_menu(&mut self, name: &str, key: &str, path: &Path, gone: bool, at: Point<Pixels>) {
        let mut entries = vec![Entry::Item(Item {
            hint: "Enter".into(),
            ..item(
                "code-git-branch",
                i18n::tr("menu.showDiff"),
                None,
                Act::ShowDiff(key.to_owned()),
            )
        })];
        // A remote path never goes to a local tool.
        if !gone && !self.remote() {
            entries.push(Entry::Item(Item {
                hint: "Shift+Enter".into(),
                ..item(
                    "indicators-square-arrow-out-up-right",
                    i18n::tr("menu.openFile"),
                    None,
                    Act::OpenFile(path.to_owned()),
                )
            }));
            entries.push(Entry::Item(item(
                "documents-folder-open",
                i18n::tr("menu.showInFileManager"),
                Some("z"),
                Act::RevealFile(path.to_owned()),
            )));
        }
        entries.push(Entry::Item(item(
            "code-copy",
            i18n::tr("menu.copyPath"),
            Some("y"),
            Act::CopyPath(path.to_owned()),
        )));
        self.open_ctx(name.to_owned(), entries, at, self.project_color(None));
    }
}

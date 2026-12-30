//! The Files section under a worktree: its folders and files, read one
//! folder at a time, without `.git` and what git ignores.
//! `workspace/files.ts` of the desktop app.
use crate::i18n;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, base::Button,
    div, phi, prelude::FluentBuilder, px, rgb, svg,
};
use skiff_client::host::HostConnection;
use skiff_core::{
    files::{Entry as FileEntry, Kind, Listing},
    project::{Project, Worktree},
};

use crate::{
    Keys, Workspace, icons,
    peek::Preview,
    ui::{Act, Entry, Item, item},
};

mod remote;

const ROW: f32 = 26.;
const NOTE: f32 = 20.;

pub fn head_key(wt: &Path) -> String {
    format!("files:{}", wt.display())
}

pub fn file_key(path: &Path) -> String {
    format!("file:{}", path.display())
}

/// Folders first, then by name: the order of a listing.
fn sorted(mut entries: Vec<FileEntry>) -> Vec<FileEntry> {
    entries.sort_by(|a, b| {
        (b.kind == Kind::Dir)
            .cmp(&(a.kind == Kind::Dir))
            .then_with(|| a.name.cmp(&b.name))
    });
    entries
}

impl Workspace {
    /// Select the preview before opening its menu, without toggling the folder.
    pub(super) fn select_file_row(&mut self, project: &str, key: &str) {
        self.selected_project = Some(project.to_owned());
        self.current = Some(key.to_owned());
        self.keys = Keys::Tree;
    }

    /// Folder pages and result previews belong to one data connection.
    /// Ledger polls must sync the source even when a reply is stale.
    pub(crate) fn read_from_source<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        source: Option<Arc<HostConnection>>,
        work: impl Future<Output = Result<T, String>> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    ) {
        self.remote_read(cx, work, move |this, read, cx| {
            if this.connection.same_data(&source) {
                done(this, read, cx);
            }
        });
    }

    /// Reads `dir` of the worktree `root` off the window's thread. `cursor`:
    /// the next page of a long folder.
    pub fn read_folder(
        &self,
        root: &Path,
        dir: &Path,
        cursor: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if !self.files_reading.borrow_mut().insert(dir.to_owned()) {
            return;
        }
        let rel = dir
            .strip_prefix(root)
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_default();
        let root = root.to_owned();
        let at = dir.to_owned();
        if self.remote() {
            let source = self.connection.data.clone();
            let data = source.clone();
            self.read_from_source(
                cx,
                source,
                async move {
                    let c = data.ok_or(i18n::tr("gpui.filesUnavailable"))?;
                    let page = skiff_client::host::data::file_list_page(
                        &c,
                        &root.to_string_lossy(),
                        &rel,
                        false,
                        cursor,
                    )
                    .await
                    .map_err(skiff_client::host::data::message)?;
                    serde_json::to_value(page)
                        .and_then(serde_json::from_value)
                        .map_err(|e| e.to_string())
                },
                move |this, read, cx| {
                    this.finish_folder(at, cursor, read);
                    cx.notify();
                },
            );
            return;
        }
        self.bg(
            cx,
            move || {
                let held = skiff_core::git::Root::open(&root).map_err(|e| format!("{e:#}"))?;
                // This computer follows a link to a folder.
                skiff_core::files::list_page(&held, &root, &rel, true, cursor.unwrap_or(0))
                    .map_err(|e| format!("{e:#}"))
            },
            move |this, read, _| this.finish_folder(at, cursor, read),
        );
    }

    fn finish_folder(&mut self, at: PathBuf, cursor: Option<usize>, read: Result<Listing, String>) {
        self.files_reading.borrow_mut().remove(&at);
        let read = match (read, cursor, self.listings.get(&at)) {
            // A next page joins the entries read before.
            (Ok(page), Some(_), Some(Ok(before))) => {
                let mut all = before.entries.clone();
                all.retain(|e| !page.entries.iter().any(|n| n.name == e.name));
                all.extend(page.entries);
                Ok(Listing {
                    entries: sorted(all),
                    truncated: page.truncated,
                    next: page.next,
                })
            }
            (read, ..) => read,
        };
        // Deleted since its parent was read: its row goes. No note.
        if let Err(e) = &read
            && e.contains("is not a folder in this worktree")
        {
            self.listings.remove(&at);
            self.folders_open.remove(&file_key(&at));
            return;
        }
        self.listings.insert(at, read);
    }

    /// Reads again `dir` and every open folder under it.
    pub fn refresh_folder(&self, root: &Path, dir: &Path, cx: &mut Context<Self>) {
        self.read_folder(root, dir, None, cx);
        for key in &self.folders_open {
            let open = Path::new(key.trim_start_matches("file:"));
            if open != dir && open.starts_with(dir) {
                self.read_folder(root, open, None, cx);
            }
        }
    }

    /// The worktree a file row's path is in.
    pub fn root_of(&self, path: &Path) -> Option<PathBuf> {
        self.projects
            .iter()
            .flat_map(|p| &p.worktrees)
            .filter(|w| path.starts_with(&w.path))
            .max_by_key(|w| w.path.components().count())
            .map(|w| w.path.clone())
    }

    /// Opens or closes a Files section or a folder. Opening reads again, so
    /// the tree is as fresh as the last click.
    pub fn files_toggle(&mut self, key: &str, open: Option<bool>, cx: &mut Context<Self>) {
        let local = !self.remote();
        let head = key.starts_with("files:");
        let set = if head {
            &mut self.files_open
        } else {
            &mut self.folders_open
        };
        let now = set.contains(key);
        let want = open.unwrap_or(!now);
        if want == now {
            return;
        }
        if want {
            set.insert(key.to_owned());
        } else {
            set.remove(key);
        }
        let mut list: Vec<&str> = set.iter().map(String::as_str).collect();
        list.sort_unstable();
        if local {
            crate::store::set(
                if head { "files_open" } else { "folders_open" },
                Some(&list.join("\n")),
            );
        }
        if want {
            let dir = PathBuf::from(key.split_once(':').map_or("", |(_, p)| p));
            if let Some(root) = self.root_of(&dir) {
                self.refresh_folder(&root, &dir, cx);
            }
        }
    }

    /// The section's rows. `p.files` says whether the project shows it.
    pub fn files_rows(
        &self,
        p: &Project,
        w: &Worktree,
        indent: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !p.files {
            return Vec::new();
        }
        let t = self.tokens;
        let key = head_key(&w.path);
        let open = self.files_open.contains(&key);
        let current = self.current.as_deref() == Some(key.as_str());
        self.note_row(&key);
        self.foldable.borrow_mut().insert(key.clone());
        self.previews
            .borrow_mut()
            .insert(key.clone(), Preview::Folder(w.path.clone()));
        let ringed = self.ringed(&key);
        let pad = (indent - 16.).max(8.);
        let (k, wt, name) = (key.clone(), w.path.clone(), p.name.clone());
        let mut rows = vec![
            div()
                .id(SharedString::from(key))
                .map(|d| self.row_a11y(d, &k, i18n::tr("menu.files"), Some(open)))
                .h(px(ROW))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .pl(px(pad))
                .pr(px(12.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(rgb(t.text_dim))
                .when(current, |d| {
                    d.bg(t.row_sel())
                        .border_l_2()
                        .border_color(rgb(t.sel_bar))
                        .pl(px(pad - 2.))
                })
                .when(ringed, |d| d.border_t_1().border_b_1())
                .when(!current, |d| d.hover(|s| s.bg(t.hover())))
                .child(
                    svg()
                        .path(icons::path("chevron"))
                        .size(px(14.))
                        .flex_none()
                        .text_color(rgb(t.text_dim))
                        .when(!open, |s| {
                            s.with_transformation(gpui::Transformation::rotate(gpui::radians(
                                -std::f32::consts::FRAC_PI_2,
                            )))
                        }),
                )
                .child(
                    svg()
                        .path(icons::path("files"))
                        .size(px(14.))
                        .flex_none()
                        .text_color(rgb(t.text_dim)),
                )
                .child(div().flex_1().min_w_0().truncate().child(i18n::tr("menu.files")))
                .on_mouse_down(MouseButton::Right, {
                    let (menu_project, row) = (name.clone(), k.clone());
                    let wt = wt.clone();
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.select_file_row(&menu_project, &row);
                        this.folder_menu(i18n::tr("menu.files"), &wt, false, e.position);
                        cx.notify();
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tree_selection = Default::default();
                    this.select_file_row(&name, &k);
                    this.files_toggle(&k, None, cx);
                    cx.notify();
                }))
                .into_any_element(),
        ];
        if open {
            self.folder_rows(p, &w.path, &w.path, 0, indent, &mut rows, cx);
        }
        rows
    }

    /// One guide per level, under each parent's chevron.
    fn guides(&self, depth: usize, indent: f32) -> impl Iterator<Item = gpui::Div> + use<> {
        let ink = self.tokens.rule_strong;
        (0..depth).map(move |level| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(indent + 12. + level as f32 * 12.))
                .w(px(1.))
                .bg(rgb(ink))
        })
    }

    /// One 20px line under a folder: "…", "Empty", or an error.
    fn file_note(&self, text: &str, depth: usize, indent: f32, error: bool) -> AnyElement {
        let t = self.tokens;
        div()
            .relative()
            .children(self.guides(depth, indent))
            .h(px(NOTE))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(indent + 6. + 18. + depth as f32 * 12.))
            .pr(px(16.))
            .text_size(px(13.))
            .text_color(rgb(if error { t.error_text } else { t.text_dim }))
            .child(div().truncate().child(text.to_owned()))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_rows(
        &self,
        p: &Project,
        root: &Path,
        dir: &Path,
        depth: usize,
        indent: f32,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let t = self.tokens;
        let Some(read) = self.listings.get(dir) else {
            // Open from a past run: read it the first time it shows.
            self.read_folder(root, dir, None, cx);
            rows.push(self.file_note("…", depth, indent, false));
            return;
        };
        let l = match read {
            Err(e) => return rows.push(self.file_note(e, depth, indent, true)),
            Ok(l) => l,
        };
        if l.entries.is_empty() && !l.truncated {
            return rows.push(self.file_note(i18n::tr("files.empty"), depth, indent, false));
        }
        for e in &l.entries {
            let path = dir.join(&e.name);
            let key = file_key(&path);
            let is_dir = e.kind == Kind::Dir;
            // A folder read as empty has nothing to open: no chevron, no fold.
            let empty = matches!(self.listings.get(&path), Some(Ok(l)) if l.entries.is_empty() && !l.truncated);
            let foldable = is_dir && !empty;
            let open = foldable && self.folders_open.contains(&key);
            let current = self.current.as_deref() == Some(key.as_str());
            self.note_row(&key);
            if foldable {
                self.foldable.borrow_mut().insert(key.clone());
            }
            // A link, FIFO, device or socket has no preview here: never followed or opened.
            match e.kind {
                Kind::Dir => {
                    self.previews
                        .borrow_mut()
                        .insert(key.clone(), Preview::Folder(path.clone()));
                }
                Kind::File => {
                    self.previews
                        .borrow_mut()
                        .insert(key.clone(), Preview::File(path.clone()));
                }
                _ => {}
            }
            let ringed = self.ringed(&key);
            let pad = indent + 6. + depth as f32 * 12.;
            let hidden = e.name.starts_with('.');
            let label = if e.kind == Kind::Link {
                format!("{} →", e.name)
            } else {
                e.name.clone()
            };
            let (k, project, menu_name, menu_path, kind) = (
                key.clone(),
                p.name.clone(),
                e.name.clone(),
                path.clone(),
                e.kind.clone(),
            );
            let click_path = path.clone();
            rows.push(
                div()
                    .id(SharedString::from(key))
                    .map(|d| self.row_a11y(d, &k, label.clone(), foldable.then_some(open)))
                    .relative()
                    .children(self.guides(depth, indent))
                    .h(px(ROW))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(pad))
                    .pr(px(16.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(rgb(if hidden { t.text_dim } else { t.text_2 }))
                    .when(current, |d| {
                        d.bg(t.row_sel())
                            .border_l_2()
                            .border_color(rgb(t.sel_bar))
                            .pl(px(pad - 2.))
                    })
                    .when(ringed, |d| d.border_t_1().border_b_1())
                    .when(!current, |d| d.hover(|s| s.bg(t.hover())))
                    .child(div().w(px(14.)).flex_none().when(foldable, |d| {
                        d.child(
                            svg()
                                .path(icons::path("chevron"))
                                .size(px(14.))
                                .text_color(rgb(t.text_dim))
                                .when(!open, |s| {
                                    s.with_transformation(gpui::Transformation::rotate(
                                        gpui::radians(-std::f32::consts::FRAC_PI_2),
                                    ))
                                }),
                        )
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .on_mouse_down(MouseButton::Right, {
                        let (menu_project, row) = (project.clone(), k.clone());
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.select_file_row(&menu_project, &row);
                            if kind == Kind::Dir {
                                this.folder_menu(&menu_name, &menu_path, true, e.position);
                            } else {
                                this.file_menu(
                                    &menu_name,
                                    &menu_path,
                                    kind == Kind::File,
                                    e.position,
                                );
                            }
                            cx.notify();
                        })
                    })
                    // A click on a folder opens or closes it. A double-click on a file opens it.
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        this.tree_selection = Default::default();
                        this.select_file_row(&project, &k);
                        if foldable {
                            this.files_toggle(&k, None, cx);
                        } else if !is_dir && e.click_count() >= 2 {
                            this.open_path(click_path.clone(), cx);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if open {
                self.folder_rows(p, root, &path, depth + 1, indent, rows, cx);
            }
        }
        // Cut: never "Empty", and the folder keeps its fold.
        if l.truncated {
            match l.next {
                None => rows.push(self.file_note(
                    i18n::tr("files.tooMany"),
                    depth,
                    indent,
                    false,
                )),
                Some(next) => {
                    let (root, dir) = (root.to_owned(), dir.to_owned());
                    rows.push(
                        Button::new(SharedString::from(format!("more:{}", dir.display())))
                            .focusable(false)
                            .line_height(phi())
                            .h(px(NOTE))
                            .flex_none()
                            .justify_start()
                            .pl(px(indent + 6. + 18. + depth as f32 * 12.))
                            .cursor_pointer()
                            .text_size(px(13.))
                            .text_color(rgb(t.text_dim))
                            .hover(|s| s.text_color(rgb(t.text)))
                            .child(i18n::tr("files.more"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.read_folder(&root, &dir, Some(next), cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
    }

    /// A right-click on a Files row or a folder's row.
    fn folder_menu(&mut self, title: &str, dir: &Path, hints: bool, at: Point<Pixels>) {
        let mut entries = vec![
            Entry::Item(item(
                "schedule-refresh-cw",
                i18n::tr("menu.refresh"),
                None,
                Act::RefreshFolder(dir.to_owned()),
            )),
            Entry::Item(item(
                "documents-folder-open",
                i18n::tr("menu.showInFileManager"),
                hints.then_some("z"),
                Act::Reveal(dir.to_owned()),
            )),
        ];
        if hints {
            entries.push(Entry::Item(item(
                "code-copy",
                i18n::tr("menu.copyPath"),
                Some("y"),
                Act::CopyPath(dir.to_owned()),
            )));
        }
        self.open_ctx(title.to_owned(), entries, at, self.project_color(None));
    }

    /// A right-click on a file's row.
    fn file_menu(&mut self, name: &str, path: &Path, regular: bool, at: Point<Pixels>) {
        let mut entries = Vec::new();
        if regular {
            entries.push(Entry::Item(Item {
                hint: "Enter".into(),
                ..item(
                    "indicators-square-arrow-out-up-right",
                    i18n::tr("menu.open"),
                    None,
                    Act::OpenFile(path.to_owned()),
                )
            }));
        }
        entries.push(Entry::Item(item(
            "documents-folder-open",
            i18n::tr("menu.showInFileManager"),
            Some("z"),
            Act::RevealFile(path.to_owned()),
        )));
        entries.push(Entry::Item(item(
            "code-copy",
            i18n::tr("menu.copyPath"),
            Some("y"),
            Act::CopyPath(path.to_owned()),
        )));
        self.open_ctx(name.to_owned(), entries, at, self.project_color(None));
    }

    /// Sidebar › Files: the project's rows show its files, or not.
    pub fn toggle_files(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(p) = self.projects.iter().find(|p| p.name == name) else {
            return;
        };
        let (name, on) = (name.to_owned(), !p.files);
        self.project_edit(cx, move || skiff_core::config::set_project_files(&name, on));
    }
}

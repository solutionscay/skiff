//! Terminal selections and paste. Images follow the Files upload path.
use crate::i18n;
use alacritty_terminal::{
    index::Column,
    selection::SelectionType,
    term::cell::{Flags, LineLength},
};
use anyhow::{Result, ensure};
use gpui::{ClipboardEntry, ClipboardItem, Context, Div, ParentElement, Styled, div, px, rgb};
use skiff_client::{
    cache::{self, Who},
    host::{HostConnection, data},
};
use skiff_core::{config, shell::quote_word};
use skiff_host_api::HostWho;
use std::{
    io::{Cursor, Read},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use crate::{Keys, Workspace, input::clean_paste};

impl crate::Screen {
    pub(crate) fn selected_text(&self) -> Option<String> {
        let selection = self.term.selection.as_ref()?;
        let mut text = self.term.selection_to_string()?;
        let range = selection.to_range(&self.term)?;
        let grid = self.term.grid();
        let cursor = grid.cursor.point;
        // Alacritty trims all trailing spaces. On the live line the cursor
        // marks the end of a prompt, including its selected trailing spaces.
        if range.end.line == cursor.line && !range.is_block {
            let row = &grid[cursor.line];
            let mut len = row.line_length().0;
            if len > 0 && len < cursor.column.0 {
                if row[Column(len - 1)].flags.contains(Flags::WIDE_CHAR) {
                    len += 1;
                }
                let start = if range.start.line == cursor.line {
                    len.max(range.start.column.0)
                } else {
                    len
                };
                let end = cursor.column.0.min(range.end.column.0 + 1);
                let at = text.len() - usize::from(selection.ty == SelectionType::Lines);
                text.insert_str(at, &" ".repeat(end.saturating_sub(start)));
            }
        }
        Some(text.replace('\u{a0}', " "))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn publish_selection(&self, cx: &mut gpui::App) {
        if let Some(text) = self.selected_text().filter(|text| !text.is_empty()) {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
    }
}

impl Workspace {
    pub(crate) fn can_paste(&self) -> bool {
        !self.hosts.down
            && !self.hosts.background
            && self.connection.matches_clipboard_route(self.remote())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn paste_primary(&mut self, cx: &mut Context<Self>) {
        if self.can_paste()
            && let Some(item) = cx.read_from_primary()
        {
            self.paste_text(&item, cx);
        }
    }

    fn paste_text(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        // ClipboardItem::text also flattens local file paths to a string.
        // A local path is not a remote upload.
        let text: String = item
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::String(value) => Some(value.text().as_str()),
                _ => None,
            })
            .collect();
        if text.is_empty() {
            return false;
        }
        let bytes = clean_paste(&text);
        if self.keys == Keys::Peek {
            self.peek_type(bytes, true);
        } else {
            self.type_bytes(bytes, true, cx);
        }
        true
    }

    pub(crate) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if !self.can_paste() {
            return;
        }
        let item = cx.read_from_clipboard();
        if item.as_ref().is_some_and(|item| self.paste_text(item, cx)) {
            return;
        }
        let mut files = Vec::new();
        let mut image = None;
        for entry in item.into_iter().flat_map(ClipboardItem::into_entries) {
            match entry {
                // drops.rs reads file lists from GTK. Other platforms read only an image here.
                ClipboardEntry::ExternalPaths(paths) if cfg!(target_os = "linux") => {
                    files.extend(paths.0);
                }
                ClipboardEntry::Image(img) if image.is_none() => image = Some(img.bytes),
                _ => {}
            }
        }
        if !files.is_empty() {
            self.paste_files(files, cx);
            return;
        }
        #[cfg(target_os = "linux")]
        if cx.compositor_name() == "X11" {
            // GPUI X11 returns only one format, image first, and skips URI lists.
            let route = self.hosts.generation;
            let client = Arc::downgrade(&self.connection.client);
            let data = self.connection.data.clone();
            let session = self.active.clone();
            let keys = self.keys.clone();
            let peek = self.peek.as_ref().map(|p| p.gen_id);
            let task = self.rt.spawn_blocking(x11::preferred);
            cx.spawn(async move |this, cx| {
                let preferred = task.await.ok().flatten();
                let _ = this.update(cx, |v, cx| {
                    if route != v.hosts.generation
                        || session != v.active
                        || keys != v.keys
                        || peek != v.peek.as_ref().map(|p| p.gen_id)
                        || !v.can_paste()
                        || !client.ptr_eq(&Arc::downgrade(&v.connection.client))
                        || (v.remote() && !v.connection.same_data(&data))
                    {
                        return;
                    }
                    match preferred {
                        Some(x11::Choice::Unavailable) => {}
                        Some(x11::Choice::Text(text)) => {
                            v.paste_text(&ClipboardItem::new_string(text), cx);
                        }
                        Some(x11::Choice::Files(paths)) => v.paste_files(paths, cx),
                        None => {
                            if let Some(bytes) = image {
                                v.paste_payload(Payload::Image(bytes), cx);
                            }
                        }
                    }
                });
            })
            .detach();
            return;
        }
        if let Some(bytes) = image {
            self.paste_payload(Payload::Image(bytes), cx);
        }
    }

    pub(crate) fn paste_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if !paths.is_empty() {
            self.paste_payload(Payload::Paths(paths), cx);
        }
    }

    fn paste_payload(&mut self, payload: Payload, cx: &mut Context<Self>) {
        if self.keys == Keys::Peek || !self.can_paste() || self.daemon_blocks_input() {
            return;
        }
        let Some(i) = self.active_index() else { return };
        let s = &self.screens[i];
        if s.exited || s.info.state == skiff_core::session::SessionState::Done {
            return;
        }
        let who = Who {
            session: s.info.id.clone(),
            title: s.name(),
            project: self
                .session_place(&s.info)
                .map(|p| self.projects[p.project].name.clone()),
        };
        let session = who.session.clone();
        let route = self.hosts.generation;
        let remote = if self.remote() {
            let Some(data) = self.image_host() else {
                self.error = Some(i18n::tr("gpui.clipboardChanged").into());
                cx.notify();
                return;
            };
            Some((data, self.shown_host_name(), self.upload_line(i, cx)))
        } else {
            None
        };
        let source = remote.as_ref().map(|(c, _, _)| c.clone());
        let progress = remote.as_ref().map(|(_, _, tx)| tx.clone());
        let task = self.rt.spawn(store(payload, who, remote));
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            if let Some(progress) = progress {
                progress.send_modify(|p| p.finished = Some(result.is_ok()));
            }
            let _ = this.update(cx, |v, cx| {
                if v.hosts.generation != route
                    || v.hosts.down
                    || v.hosts.background
                    || v.active.as_deref() != Some(&session)
                    || !v.connection.matches_clipboard_route(v.remote())
                    || (source.is_some() && !v.connection.same_data(&source))
                    || v.remote() != source.is_some()
                    || v.remote() && v.image_host().is_none()
                {
                    return;
                }
                match result {
                    Ok(typed) => {
                        let Some(i) = v.active_index() else { return };
                        if v.screens[i].exited
                            || v.screens[i].info.state == skiff_core::session::SessionState::Done
                        {
                            return;
                        }
                        if source.is_some() || !typed.stored.is_empty() {
                            let color = if v.tokens.light { v.tokens.ok } else { 0x7fd08a };
                            v.screens[i].signal_image(color);
                            cx.spawn(async move |this, cx| {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_secs(1))
                                    .await;
                                let _ = this.update(cx, |_, cx| cx.notify());
                            })
                            .detach();
                        }
                        let text: String = typed.words.iter().map(|word| format!("{word} ")).collect();
                        v.type_bytes(clean_paste(&text), true, cx);
                        if typed.too_large {
                            let limit = config::load().unwrap_or_default().skiff_agent.cache_max_mb();
                            v.error = Some(i18n::arg("files.tooLarge", "mb", limit));
                            cx.notify();
                        }
                    }
                    Err(e) => {
                        v.error = Some(e.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

enum Payload {
    Paths(Vec<PathBuf>),
    Image(Vec<u8>),
}

fn cache_dir() -> Result<PathBuf> {
    cache::ensure(&config::load().unwrap_or_default())
}

async fn store(
    payload: Payload,
    who: Who,
    remote: Option<(Arc<HostConnection>, String, Progress)>,
) -> Result<cache::Typed> {
    let typed = match payload {
        Payload::Paths(paths) => match remote {
            Some((c, name, progress)) => upload(paths, &who, c, name, progress).await?,
            None => {
                tokio::task::spawn_blocking(move || {
                    let cfg = config::load().unwrap_or_default();
                    cache::files(&cache::ensure(&cfg)?, &paths, cache::max_bytes(&cfg))
                })
                .await??
            }
        },
        Payload::Image(bytes) => {
            let png = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
                let image = image::load_from_memory(&bytes)?;
                let mut png = Cursor::new(Vec::new());
                image.write_to(&mut png, image::ImageFormat::Png)?;
                Ok(png.into_inner())
            })
            .await??;
            let uploaded = if let Some((c, name, progress)) = remote {
                ensure!(!c.is_closed(), i18n::tr("gpui.clipboardClosed"));
                progress.send_modify(|p| {
                    p.count = 1;
                    p.size = png.len() as u64;
                });
                Some(
                    data::drop_send(
                        &c,
                        "clipboard.png",
                        png.clone(),
                        Some(host_who(&who)),
                        Some(&name),
                    )
                    .await
                    .map_err(anyhow::Error::msg)?,
                )
            } else {
                None
            };
            let path =
                tokio::task::spawn_blocking(move || cache::store(&cache_dir()?, &png, "png")).await??;
            cache::Typed {
                words: vec![quote_word(
                    &uploaded.unwrap_or_else(|| path.to_string_lossy().into_owned()),
                )],
                stored: vec![cache::Stored { path, name: None }],
                too_large: false,
            }
        }
    };
    // A failed index write does not discard a successful paste.
    tokio::task::spawn_blocking(move || {
        if !typed.stored.is_empty() {
            let recorded = cache_dir().and_then(|dir| {
                typed
                    .stored
                    .iter()
                    .try_for_each(|i| cache::record(&dir, &i.path, i.name.as_deref(), Some(&who)))
            });
            if let Err(e) = recorded {
                eprintln!("skiff: files: {e}");
            }
        }
        typed
    })
    .await
    .map_err(Into::into)
}

fn host_who(who: &Who) -> HostWho {
    HostWho {
        session: who.session.clone(),
        title: who.title.clone(),
        project: who.project.clone(),
    }
}

async fn upload(
    paths: Vec<PathBuf>,
    who: &Who,
    c: Arc<HostConnection>,
    name: String,
    progress: Progress,
) -> Result<cache::Typed> {
    // Check the whole list before sending the first file, as drops.rs does.
    let files = paths
        .iter()
        .map(|p| data::drop_file(&c, p, Some(&name)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(anyhow::Error::msg)?;
    progress.send_modify(|p| {
        p.size = files.iter().map(|f| f.size).sum();
        p.count = files.len();
    });
    let mut typed = cache::Typed::default();
    for file in files {
        ensure!(!c.is_closed(), i18n::tr("gpui.clipboardClosed"));
        let path = file.path.clone();
        let local = tokio::task::spawn_blocking(move || -> Option<_> {
            let mut head = Vec::new();
            std::fs::File::open(&path)
                .ok()?
                .take(64 * 1024)
                .read_to_end(&mut head)
                .ok()?;
            let ext = cache::image_ext(&head, path.extension().and_then(|e| e.to_str()))?;
            Some((ext, std::fs::read(path).ok()?))
        })
        .await?;
        let path = data::drop_send_file(&c, &file, Some(host_who(who)), Some(&name), |n| {
            progress.send_modify(|p| p.sent += n);
        })
        .await
        .map_err(anyhow::Error::msg)?;
        progress.send_modify(|p| p.done += 1);
        typed.words.push(quote_word(&path));
        if let Some((ext, bytes)) = local {
            let path =
                tokio::task::spawn_blocking(move || cache::store(&cache_dir()?, &bytes, ext)).await??;
            typed.stored.push(cache::Stored {
                path,
                name: Some(file.name),
            });
        }
    }
    Ok(typed)
}

/// Consult the original X selection only when GPUI returned no text.
/// Never interpret plain text as a file list, even if it looks like a URL.
#[cfg(target_os = "linux")]
mod x11 {
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };
    use x11rb::{
        connection::Connection,
        protocol::{
            Event,
            xproto::{AtomEnum, ConnectionExt, CreateWindowAux, WindowClass},
        },
    };

    pub(super) enum Choice {
        Unavailable,
        Text(String),
        Files(Vec<PathBuf>),
    }

    pub(super) fn preferred() -> Option<Choice> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let atom = |name: &[u8]| Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom);
        let selection = atom(b"CLIPBOARD")?;
        let owner = || Some(conn.get_selection_owner(selection).ok()?.reply().ok()?.owner);
        let original = owner().filter(|id| *id != x11rb::NONE)?;
        let window = conn.generate_id().ok()?;
        conn.create_window(
            0,
            window,
            conn.setup().roots[screen].root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )
        .ok()?;
        let deadline = Instant::now() + Duration::from_secs(1);
        let read = |target: u32| {
            conn.convert_selection(window, selection, target, target, x11rb::CURRENT_TIME)
                .ok()?;
            conn.flush().ok()?;
            while Instant::now() < deadline {
                match conn.poll_for_event().ok()? {
                    Some(Event::SelectionNotify(e)) if e.target == target => {
                        if e.property != target || owner()? != original {
                            return None;
                        }
                        let reply = conn
                            .get_property(true, window, target, AtomEnum::ANY, 0, i32::MAX as u32)
                            .ok()?
                            .reply()
                            .ok()?;
                        return (reply.bytes_after == 0).then_some(reply);
                    }
                    None => std::thread::sleep(Duration::from_millis(2)),
                    _ => {}
                }
            }
            None
        };
        let targets = read(atom(b"TARGETS")?)?.value32()?.collect::<Vec<_>>();
        for name in [
            "UTF8_STRING",
            "text/plain;charset=utf-8",
            "text/plain",
            "STRING",
            "text/uri-list",
        ] {
            let target = atom(name.as_bytes())?;
            if !targets.contains(&target) {
                continue;
            }
            let Some(reply) = read(target) else {
                return Some(Choice::Unavailable);
            };
            if reply.format != 8 {
                return Some(Choice::Unavailable);
            }
            let text = if name == "STRING" {
                reply.value.into_iter().map(char::from).collect()
            } else {
                String::from_utf8(reply.value).ok()?
            };
            if text.is_empty() {
                continue;
            }
            if name != "text/uri-list" {
                return Some(Choice::Text(text));
            }
            let paths: Vec<_> = text
                .lines()
                .filter_map(|line| url::Url::parse(line).ok())
                .filter(|url| url.scheme() == "file")
                .filter_map(|url| url.to_file_path().ok())
                .collect();
            if !paths.is_empty() {
                return Some(Choice::Files(paths));
            }
        }
        None
    }
}

type Progress = tokio::sync::watch::Sender<Upload>;

#[derive(Default, Copy, Clone, PartialEq)]
struct Upload {
    count: usize,
    done: usize,
    size: u64,
    sent: u64,
    finished: Option<bool>,
}

pub(crate) struct UploadLine {
    progress: tokio::sync::watch::Receiver<Upload>,
    visible: Option<Upload>,
}

impl Workspace {
    // uploadProgress.ts: suppress fast uploads and sample Host replies at most
    // once per 100 ms. A newer upload owns the same corner of this pane.
    fn upload_line(&mut self, i: usize, cx: &mut Context<Self>) -> Progress {
        let (tx, progress) = tokio::sync::watch::channel(Upload::default());
        let rx = progress.clone();
        let id = self.screens[i].info.id.clone();
        let route = self.hosts.generation;
        self.screens[i].upload = Some(UploadLine {
            progress,
            visible: None,
        });
        cx.spawn(async move |this, cx| {
            let mut delay = 400;
            loop {
                cx.background_executor().timer(Duration::from_millis(delay)).await;
                let next = this.update(cx, |v, cx| {
                    v.with_host(route, |v| {
                        let i = v.find(&id)?;
                        let slot = &mut v.screens[i].upload;
                        let line = slot.as_mut()?;
                        if !rx.same_channel(&line.progress) {
                            return None;
                        }
                        let at = *rx.borrow();
                        if line.visible.is_some_and(|p| p.finished.is_some())
                            || (line.visible.is_none() && at.finished.is_some())
                        {
                            *slot = None;
                            cx.notify();
                            return None;
                        }
                        if at.count != 0 && line.visible != Some(at) {
                            line.visible = Some(at);
                            cx.notify();
                        }
                        Some(match at.finished {
                            None => 100,
                            Some(true) => 2000,
                            Some(false) => 5000,
                        })
                    })
                    .flatten()
                });
                let Ok(Some(ms)) = next else { break };
                delay = ms;
            }
        })
        .detach();
        tx
    }

    pub(crate) fn upload_status(&self, i: usize) -> Option<Div> {
        use crate::settings::size_text;
        let p = self.screens[i].upload.as_ref()?.visible?;
        let text = match p.finished {
            None => i18n::tn(
                "upload.sending",
                p.count,
                &[
                    ("current", &(p.done + 1).min(p.count).to_string()),
                    ("sent", &size_text(p.sent)),
                    ("size", &size_text(p.size)),
                ],
            ),
            Some(true) => i18n::tn("upload.done", p.count, &[("size", &size_text(p.size))]),
            Some(false) => i18n::tn("upload.failed", p.count, &[("done", &p.done.to_string())]),
        };
        let t = self.tokens;
        let failed = p.finished == Some(false);
        Some(
            div()
                .absolute()
                .left(px(8.))
                .bottom(px(8.))
                .py(px(6.))
                .px(px(8.))
                .bg(rgb(t.bg_deep))
                .border_1()
                .border_color(rgb(if failed { t.error } else { t.rule_strong }))
                .text_size(px(12.))
                .text_color(rgb(if failed { t.error } else { t.text_2 }))
                .child(text),
        )
    }
}

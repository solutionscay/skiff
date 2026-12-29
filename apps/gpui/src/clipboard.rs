//! Terminal selections and paste. Images follow the Files upload path.
use crate::i18n;
use alacritty_terminal::{
    index::Column,
    selection::SelectionType,
    term::cell::{Flags, LineLength},
};
use anyhow::{Result, ensure};
use gpui::{ClipboardEntry, ClipboardItem, Context};
use skiff_client::{
    cache::{self, Who},
    host::{HostConnection, data},
};
use skiff_core::{config, shell::quote_word};
use skiff_host_api::HostWho;
use std::{io::Cursor, sync::Arc};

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
    fn can_paste(&self) -> bool {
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
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if self.paste_text(&item, cx) {
            return;
        }
        let Some(bytes) = item.into_entries().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image.bytes),
            _ => None,
        }) else {
            return;
        };
        // Desktop's peek handles text only.
        if self.keys == Keys::Peek {
            return;
        }
        let Some(i) = self.active_index() else { return };
        let s = &self.screens[i];
        if s.exited {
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
                return;
            };
            Some((data, self.shown_host_name()))
        } else {
            None
        };
        let source = remote.as_ref().map(|(c, _)| c.clone());
        let task = self.rt.spawn(store_image(bytes, who, remote));
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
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
                    Ok(path) => {
                        if let Some(i) = v.active_index() {
                            let color = if v.tokens.light {
                                v.tokens.ok
                            } else {
                                0x7fd08a
                            };
                            v.screens[i].signal_image(color);
                            cx.spawn(async move |this, cx| {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_secs(1))
                                    .await;
                                let _ = this.update(cx, |_, cx| cx.notify());
                            })
                            .detach();
                        }
                        v.type_bytes(clean_paste(&format!("{} ", quote_word(&path))), true, cx)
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

async fn store_image(
    bytes: Vec<u8>,
    who: Who,
    remote: Option<(Arc<HostConnection>, String)>,
) -> Result<String> {
    let png = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        let image = image::load_from_memory(&bytes)?;
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png)?;
        Ok(png.into_inner())
    })
    .await??;
    let uploaded = if let Some((c, name)) = remote {
        ensure!(!c.is_closed(), i18n::tr("gpui.clipboardClosed"));
        let record = HostWho {
            session: who.session.clone(),
            title: who.title.clone(),
            project: who.project.clone(),
        };
        Some(
            data::drop_send(&c, "clipboard.png", png.clone(), Some(record), Some(&name))
                .await
                .map_err(anyhow::Error::msg)?,
        )
    } else {
        None
    };
    tokio::task::spawn_blocking(move || {
        let dir = cache::ensure(&config::load().unwrap_or_default())?;
        let path = cache::store(&dir, &png, "png")?;
        if let Err(e) = cache::record(&dir, &path, None, Some(&who)) {
            eprintln!("skiff: files: {e}");
        }
        Ok(uploaded.unwrap_or_else(|| path.to_string_lossy().into_owned()))
    })
    .await?
}

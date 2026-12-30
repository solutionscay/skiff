//! A Host serves its Ledger and bounded result previews by uid. No remote
//! path goes to a local opener or to the local Ledger.
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Image, ImageFormat, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, div, img, px,
    rgb,
};
use skiff_client::host::{HostConnection, data};
use skiff_host_api::{Capability, FileContent, HostFile};

use super::{Motion, Tab};
use crate::{
    Keys, Workspace,
    i18n::{fill, tr},
    peek::Peek,
};

pub(super) struct ResultPreview {
    gen_id: u64,
    uid: String,
    title: String,
    body: Body,
    scroll: gpui::ScrollHandle,
}

#[derive(Default)]
struct Body {
    note: Option<String>,
    error: bool,
    text: Option<SharedString>,
    image: Option<Arc<Image>>,
}

impl Workspace {
    pub(crate) fn ledger_connection(&self) -> Option<&Arc<HostConnection>> {
        let endpoint = self.hosts.find(self.hosts.shown.as_deref()?)?;
        let id = self.connection.identity.as_ref()?;
        let c = self.connection.data.as_ref()?;
        (!self.hosts.down
            && endpoint.host_id.as_deref() == Some(id.as_str())
            && &c.hello().host.host_id == id
            && !c.is_closed()
            && c.hello().require(&Capability::ledger_read()).is_ok())
        .then_some(c)
    }

    pub(super) fn sync_ledger_source(&mut self) {
        if !self.remote() {
            return;
        }
        let source = self.ledger_connection().cloned();
        match (&self.ledger.source, &source) {
            (None, None) => return,
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) => return,
            _ => {}
        }
        if let Some(old) = self.ledger.preview.take()
            && self.peek.as_ref().is_some_and(|p| p.gen_id == old.gen_id)
        {
            self.end_preview();
        }
        let l = &mut self.ledger;
        // A Host that went away keeps its last rows: Mission control draws
        // its dimmed block from them. A new connection reads them again.
        let lost = source.is_none();
        if l.source.is_some() {
            l.editor.disconnected();
        }
        l.source = source;
        l.reading = false;
        l.stamp.clear();
        l.results.clear();
        if let Some(c) = &l.source {
            l.has_schedules = c.hello().require(&Capability::schedules()).is_ok();
            if !l.has_schedules {
                l.tab = Tab::Tasks;
            }
        }
        if !lost {
            l.rows.clear();
            l.error = None;
            l.loaded = false;
        }
        l.lit = None;
        l.flash = None;
        l.motion.replace(Motion::default());
        l.generation += 1;
        l.cache.replace(None);
    }

    pub(super) fn read_remote_ledger(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.ledger.source.clone() else {
            return;
        };
        let c = source.clone();
        let old = self.ledger.stamp.clone();
        let asked = self.ledger.editor.asked;
        let schedules = self.ledger.has_schedules;
        self.ledger.reading = true;
        self.remote_read(
            cx,
            async move {
                let stamp = data::ledger_stamp(&c).await.unwrap_or_default();
                if !stamp.is_empty() && stamp == old {
                    return Ok(None);
                }
                let list = if schedules {
                    Some(data::schedule_list(&c).await.map_err(|e| e.to_string()))
                } else {
                    None
                };
                Ok(Some((
                    list,
                    data::ledger_rows(&c)
                        .await
                        .map(|rows| (stamp, rows))
                        .map_err(|e| e.to_string()),
                )))
            },
            move |this, got, cx| {
                let before = this.ledger.generation;
                this.sync_ledger_source();
                if this.ledger.generation != before {
                    cx.notify();
                }
                let l = &mut this.ledger;
                if !l
                    .source
                    .as_ref()
                    .is_some_and(|now| Arc::ptr_eq(now, &source))
                {
                    return;
                }
                l.reading = false;
                let (list, got) = match got {
                    Ok(None) => return,
                    Ok(Some(reply)) => reply,
                    Err(error) => (None, Err(error)),
                };
                match got {
                    Ok((stamp, rows)) => {
                        l.stamp = stamp;
                        l.results = rows
                            .iter()
                            .filter(|r| r.result_exists)
                            .map(|r| r.uid.clone())
                            .collect();
                        l.rows = rows.into_iter().map(crate::side::host_task).collect();
                        l.error = None;
                    }
                    Err(error) => {
                        l.stamp.clear();
                        l.rows.clear();
                        l.results.clear();
                        l.error = Some(error);
                    }
                }
                if let Some(Ok(list)) = &list {
                    l.results.extend(
                        list.iter()
                            .flat_map(|s| &s.runs)
                            .flat_map(|r| std::iter::once(&r.row).chain(&r.kids))
                            .filter(|r| r.result_exists)
                            .map(|r| r.uid.clone()),
                    );
                }
                l.loaded = true;
                l.generation += 1;
                l.cache.replace(None);
                cx.notify();
                if let Some(p) = &l.preview
                    && !l.results.contains(&p.uid)
                    && this
                        .peek
                        .as_ref()
                        .is_some_and(|peek| peek.gen_id == p.gen_id)
                {
                    l.preview = None;
                    this.end_preview();
                }
                if let Some(list) = list {
                    if asked == this.ledger.editor.asked {
                        this.ledger.clock = std::time::Instant::now();
                        this.apply_schedule_list(
                            list.map(crate::settings::schedules::host_list),
                            cx,
                        );
                    } else {
                        this.ledger.stamp.clear();
                    }
                }
            },
        );
    }

    pub(crate) fn open_remote_result(&mut self, uid: &str, cx: &mut Context<Self>) {
        self.sync_ledger_source();
        let Some(source) = self.ledger.source.clone() else {
            return;
        };
        if !self.mission_result(uid) {
            return;
        }
        let Some(row) = self.ledger.rows.iter().find(|r| r.uid == uid) else {
            return;
        };
        let title = fill(tr("peek.result"), &[("title", &Self::row_title(row))]);
        self.end_preview();
        self.peek_gen += 1;
        let gen_id = self.peek_gen;
        self.peek_row = self.current.clone();
        self.peek = Some(Peek {
            key: self.current.clone().unwrap_or_default(),
            gen_id,
            closed: false,
            card: None,
            tool: None,
        });
        self.keys = Keys::Peek;
        self.ledger.ours = Some(gen_id);
        self.ledger.preview = Some(ResultPreview {
            gen_id,
            uid: uid.to_owned(),
            title,
            scroll: gpui::ScrollHandle::new(),
            body: Body {
                note: Some(fill(
                    tr("peek.loadingFile"),
                    &[("host", &self.shown_host_name())],
                )),
                ..Body::default()
            },
        });
        let uid = uid.to_owned();
        let c = source.clone();
        self.remote_read(
            cx,
            async move {
                data::ledger_result(&c, &uid)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |this, file, cx| {
                if !this.connection.same_data(&Some(source))
                    || !this
                        .peek
                        .as_ref()
                        .is_some_and(|p| !p.closed && p.gen_id == gen_id)
                {
                    return;
                }
                if let Some(view) = &mut this.ledger.preview
                    && view.gen_id == gen_id
                {
                    view.body = match file {
                        Ok(file) => Body::file(file),
                        Err(error) => Body {
                            note: Some(fill(
                                tr("peek.noneReason"),
                                &[("none", tr("peek.noPreview")), ("error", &error)],
                            )),
                            error: true,
                            ..Body::default()
                        },
                    };
                    cx.notify();
                }
            },
        );
    }

    pub(crate) fn ledger_result_view(&self, gen_id: u64) -> Option<(String, AnyElement)> {
        let p = self
            .ledger
            .preview
            .as_ref()
            .filter(|p| p.gen_id == gen_id)?;
        let t = self.tokens;
        let mut body = div()
            .id(SharedString::from(format!(
                "ledger-result:{}:{gen_id}",
                self.hosts.generation
            )))
            .size_full()
            .overflow_scroll()
            .track_scroll(&p.scroll)
            .py(px(8.))
            .px(px(16.))
            .text_color(rgb(t.text));
        if let Some(note) = &p.body.note {
            body = body.child(
                div()
                    .py(px(4.))
                    .text_size(px(12.))
                    .text_color(rgb(if p.body.error { t.error } else { t.text_2 }))
                    .child(note.clone()),
            );
        }
        if let Some(text) = &p.body.text {
            body = body.child(
                div()
                    .mt(px(4.))
                    .font_family("JetBrains Mono")
                    .text_size(px(13.))
                    .line_height(px(18.2))
                    .whitespace_nowrap()
                    .child(text.clone()),
            );
        }
        if let Some(image) = &p.body.image {
            body = body.child(
                img(image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
        }
        let frame = div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(body)
            .child(self.overlay_scrollbar_on(&p.scroll, gpui::base::ScrollbarAxis::Both));
        Some((p.title.clone(), frame.into_any_element()))
    }
}

impl Body {
    fn file(f: HostFile) -> Self {
        let size = if f.size >= 1024 * 1024 {
            format!("{:.1} MiB", f.size as f64 / 1048576.)
        } else {
            format!("{} KiB", f.size.div_ceil(1024))
        };
        let mut body = Self::default();
        body.note = match f.content {
            FileContent::Link => Some(fill(
                tr("view.link"),
                &[("target", f.target.as_deref().unwrap_or("?"))],
            )),
            FileContent::Binary => Some(fill(tr("view.binaryFile"), &[("size", &size)])),
            FileContent::Text => {
                body.text = f
                    .text
                    .filter(|s| !s.is_empty())
                    .map(|s| s.replace('\t', "    ").into());
                if body.text.is_none() {
                    Some(tr("view.emptyFile").into())
                } else {
                    f.truncated
                        .then(|| fill(tr("view.fileLong"), &[("kib", "512")]))
                }
            }
            FileContent::Image if f.truncated => Some(fill(
                tr("view.imageLarge"),
                &[("size", &size), ("mib", "5")],
            )),
            FileContent::Image => {
                let format = match f.mime.as_deref() {
                    Some("image/png") => Some(ImageFormat::Png),
                    Some("image/jpeg") => Some(ImageFormat::Jpeg),
                    Some("image/gif") => Some(ImageFormat::Gif),
                    Some("image/webp") => Some(ImageFormat::Webp),
                    Some("image/bmp") => Some(ImageFormat::Bmp),
                    Some("image/x-icon") => Some(ImageFormat::Ico),
                    _ => None,
                };
                body.image = format
                    .zip(f.bytes)
                    .map(|(kind, bytes)| Arc::new(Image::from_bytes(kind, bytes)));
                body.image.is_none().then(|| tr("peek.noPreview").into())
            }
        };
        body
    }
}

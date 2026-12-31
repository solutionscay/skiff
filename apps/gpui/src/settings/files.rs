//! Settings › Files, as `appearance/imagesPage.ts` and `styles/images.css`
//! draw it: the size limit of one cached file, a tool row (search, count,
//! Open, Insert, Pin, Copy path, Delete), then the library as a gallery. A
//! tile shows a thumbnail for an image and a type icon for another file.
use crate::i18n;
mod images;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{
    AnyElement, Bounds, ClickEvent, ClipboardItem, Context, FocusHandle, FontWeight,
    HighlightStyle, Hsla, InteractiveElement, IntoElement, Modifiers, ObjectFit, ParentElement,
    Pixels, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    StyledText, Window, base::Button, canvas, div, img, point, prelude::FluentBuilder, px, rgb,
    svg,
};
use skiff_client::{
    cache::{self, Image, Who},
    host::data,
};
use skiff_host_api::{HostCacheImage, HostImage, HostWho};
use skiff_core::{
    config::{self, SkiffAgentKey},
    open::{self, Plan},
    protocol::InputOrigin,
    session::SessionState,
    shell::quote_word,
};

use super::{
    Tab,
    kit::Col,
    label_end, page_width,
    stops::{At, Kind, Run},
};
use crate::{
    Keys, Workspace, icons,
    inputs::Look,
    theme::mix,
    ui::{Act, Confirm},
};

/// The search field, the size limit's picker, and the pick that a confirmed Delete sends.
const SEARCH: &str = "set.files.search";
/// The search field of the Files dialog.
const PICK_SEARCH: &str = "set.files.pick";
const LIMIT: &str = "set.files.limit";
const DELETE: &str = "set.files.delete";
/// The gallery's one stop: the current tile has the gallery's keys.
const GRID: &str = "set.files.grid";

/// The size limit's choices, in MB.
const LIMITS: [u32; 7] = [10, 25, 50, 100, 250, 500, 1024];

/// `--set-label`, the content, `--set-end` of a page `width` px wide.
fn limit_cols(width: f32) -> [Col; 3] {
    let (label, end) = label_end(width);
    [Col::W(label), Col::Grow, Col::W(end)]
}

/// The least width of a tile.
const TILE_W: f32 = 208.;
/// The least width of the search cell: its 12px sides and the word "Search".
const SEARCH_MIN: f32 = 72.;

/// `.img-pic`: the picture cell is 160px high with its 1px rule. `.img-pic img`
/// keeps 8px over and under the picture and 12px at its sides.
const PIC_H: f32 = 160.;
const PIC_GAP_Y: f32 = 8.;
const PIC_GAP_X: f32 = 12.;
/// The height the picture has: the cell less its rule and the room over and under.
const PIC_ROOM: f32 = PIC_H - 1. - 2. * PIC_GAP_Y;

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {
    /// The library, newest first.
    list: Vec<Image>,
    /// This computer's size limit in MB. `None` until read.
    limit: Option<u32>,
    /// Why the library did not load.
    error: Option<String>,
    /// Why the last Open, Pin, Delete or limit change failed.
    fault: Option<String>,
    /// The selected paths.
    sel: HashSet<String>,
    /// Where a Shift+click starts.
    anchor: Option<String>,
    /// The current tile: the one the gallery's keys start from.
    now: Option<String>,
    /// The columns of the gallery in the last frame.
    cols: Cell<u16>,
    /// The current tile moved by a key: the gallery scrolls to it.
    follow: Cell<bool>,
    /// In the Files dialog: the gallery's scroll, and where the current tile is.
    scroll: ScrollHandle,
    spot: Rc<Cell<Bounds<Pixels>>>,
    /// A remote Host's thumbnails, by its cache path, as the Host sent
    /// them. `None`: the Host sent no picture this app draws. No path of
    /// that Host is read on this computer.
    thumbs: HashMap<String, Option<Arc<gpui::Image>>>,
    /// A read of thumbnails runs.
    thumbing: bool,
}

/// The thumbnails one read asks the Host for.
const THUMBS: usize = 12;
/// The long side of a thumbnail, as the desktop app asks for it.
const THUMB_PX: u32 = 480;

/// One file of a remote Host's library, in the shape the gallery draws.
fn host_image(i: HostCacheImage) -> Image {
    Image {
        path: i.path,
        entry: cache::Entry {
            file: i.file,
            name: i.name,
            session: i.session,
            title: i.title,
            project: i.project,
            at: i.at,
            pinned: i.pinned,
        },
        size: i.size,
    }
}

/// The picture of a Host's answer. `None`: a format this app does not draw.
fn host_picture(i: HostImage) -> Option<Arc<gpui::Image>> {
    let format = match i.mime.as_str() {
        "image/png" => gpui::ImageFormat::Png,
        "image/jpeg" => gpui::ImageFormat::Jpeg,
        "image/gif" => gpui::ImageFormat::Gif,
        "image/webp" => gpui::ImageFormat::Webp,
        "image/bmp" => gpui::ImageFormat::Bmp,
        _ => return None,
    };
    Some(Arc::new(gpui::Image::from_bytes(format, i.bytes)))
}

/// The Files dialog, as `appearance/imagesDialog.ts` opens it: the gallery
/// in a modal, where Insert types into the pane that had the keys.
pub struct Dialog {
    files: State,
    /// The session of the pane that had the keys when the dialog opened.
    target: Option<String>,
    /// The library is not read yet: the search field takes the keys when it is.
    fresh: bool,
    /// What had the keys when the dialog opened.
    back: Keys,
    opener: Option<FocusHandle>,
    host: FocusHandle,
    close: FocusHandle,
    grid: FocusHandle,
}

/// A time in the system's zone.
pub(super) struct Local {
    pub year: i32,
    pub yday: i32,
    pub mon: usize,
    pub mday: i32,
    pub wday: usize,
    pub hour: i32,
    pub min: i32,
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Unix ms as a date and a time in the system's zone.
pub(super) fn local(ms: u64) -> Local {
    let secs = (ms / 1000) as libc::time_t;
    // SAFETY: `localtime_r` reads `secs` and writes only `tm`.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    Local {
        year: tm.tm_year,
        yday: tm.tm_yday,
        mon: tm.tm_mon.clamp(0, 11) as usize,
        mday: tm.tm_mday,
        wday: tm.tm_wday.clamp(0, 6) as usize,
        hour: tm.tm_hour,
        min: tm.tm_min,
    }
}

/// `clockTime`: "2:05 PM".
pub(super) fn clock_time(ms: u64) -> String {
    let l = local(ms);
    // Settings › Appearance › Clock.
    if !crate::timeset::hour12() {
        return format!("{:02}:{:02}", l.hour, l.min);
    }
    i18n::clock12(l.hour, l.min)
}

/// `compactWhen`: the time today, else the day: "Oct 29".
fn compact_when(ms: u64) -> String {
    let (at, now) = (local(ms), local(now_ms()));
    if at.year == now.year && at.yday == now.yday {
        clock_time(ms)
    } else {
        i18n::month_day(at.mon, at.mday)
    }
}

/// `size`: "512 B", "1.5 MB".
pub(crate) fn size_text(n: u64) -> String {
    let f = n as f64;
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", f / 1024.)
    } else if n < 1024 * 1024 * 1024 {
        format!("{:.1} MB", f / (1024. * 1024.))
    } else {
        format!("{:.1} GB", f / (1024. * 1024. * 1024.))
    }
}

/// "100 MB", "1 GB".
fn mb_text(mb: u32) -> String {
    if mb >= 1024 && mb % 1024 == 0 {
        format!("{} GB", mb / 1024)
    } else {
        format!("{mb} MB")
    }
}

/// Lower case with no accents.
fn fold_char(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        _ => c,
    }
}

fn fold(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// The query's words, folded.
fn query_words(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_owned).collect()
}

/// `marked`: the text, with each part that matches a word of the query in
/// weight 600 and `color`.
fn marked(text: &str, words: &[String], color: Hsla) -> StyledText {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let folded: Vec<char> = chars.iter().map(|&(_, c)| fold_char(c)).collect();
    let mut on = vec![false; chars.len()];
    for word in words {
        let word: Vec<char> = word.chars().collect();
        if word.is_empty() || word.len() > folded.len() {
            continue;
        }
        for at in 0..=folded.len() - word.len() {
            if folded[at..at + word.len()] == word[..] {
                on[at..at + word.len()].fill(true);
            }
        }
    }
    // The byte where character `n` starts.
    let byte = |n: usize| chars.get(n).map_or(text.len(), |&(b, _)| b);
    let mut runs = Vec::new();
    let mut n = 0;
    while n < on.len() {
        let mut end = n;
        while end < on.len() && on[end] == on[n] {
            end += 1;
        }
        if on[n] {
            runs.push((
                byte(n)..byte(end),
                HighlightStyle {
                    color: Some(color),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            ));
        }
        n = end;
    }
    StyledText::new(text.to_owned()).with_highlights(runs)
}

/// An image, as the cache keeps it: not in `files/`.
fn is_image(i: &Image) -> bool {
    !i.entry.file.starts_with("files/")
}

/// The last part of the file's key in the cache.
fn file_base(i: &Image) -> &str {
    i.entry.file.rsplit('/').next().unwrap_or(&i.entry.file)
}

/// `shownName`: the dropped file's name; "Pasted image" for a paste; else
/// the kind of image, never its cache hash.
fn shown_name(i: &Image) -> String {
    if let Some(name) = i.entry.name.as_deref().filter(|n| !n.is_empty()) {
        return name.to_owned();
    }
    if !is_image(i) {
        return file_base(i).to_owned();
    }
    if i.entry.session.as_deref().is_some_and(|s| !s.is_empty()) {
        return i18n::tr("images.pasted").to_owned();
    }
    match i.entry.file.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() => i18n::arg("images.ofType", "ext", &ext.to_uppercase()),
        _ => i18n::tr("images.image").to_owned(),
    }
}

/// `extOf`: the file's extension in capitals, five characters at most. Empty with none.
fn ext_of(i: &Image) -> String {
    let name = i
        .entry
        .name
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| file_base(i));
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => {
            ext.to_uppercase().chars().take(5).collect()
        }
        _ => String::new(),
    }
}

/// "1 file", "3 files".
fn files_text(n: usize) -> String {
    i18n::tn("images.files", n, &[])
}

/// The dialog's gallery scrolls so the tile at `bounds` shows.
fn reveal(list: &ScrollHandle, bounds: Bounds<Pixels>) {
    let view = list.bounds();
    let (top, bottom) = (f32::from(view.origin.y), f32::from(view.bottom()));
    let (a, z) = (f32::from(bounds.origin.y), f32::from(bounds.bottom()));
    let offset = list.offset();
    if a < top {
        list.set_offset(point(offset.x, offset.y + px(top - a)));
    } else if z > bottom {
        list.set_offset(point(offset.x, offset.y - px(z - bottom)));
    }
}

/// The cache folder, made when it is missing.
fn cache_dir() -> anyhow::Result<PathBuf> {
    let cfg = config::load().unwrap_or_default();
    cache::ensure(&cfg)
}

/// `open_image`: an image opens with Open with › Images, else the system's
/// app. Another file opens as its kind says.
fn open_file(path: PathBuf) -> anyhow::Result<()> {
    if !path.is_file() {
        anyhow::bail!("{}: {}", i18n::local("The file is gone", "El archivo ya no existe", "文件已不存在"), path.display());
    }
    let open = config::client::load()?.open;
    match open::plan_file(&path, &open) {
        Plan::Run(script) if !open::previews_file(&path, &open) => {
            let cwd = path
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/"));
            open::start(&script, &cwd)
        }
        _ => open::open_default(&path),
    }
}

impl Workspace {
    /// The gallery on screen: the Files dialog's, else the Settings page's.
    fn gallery(&self) -> Option<&State> {
        match &self.images {
            Some(d) => Some(&d.files),
            None => self.settings.as_ref().map(|s| &s.files),
        }
    }

    fn gallery_mut(&mut self) -> Option<&mut State> {
        match &mut self.images {
            Some(d) => Some(&mut d.files),
            None => self.settings.as_mut().map(|s| &mut s.files),
        }
    }

    /// The search field of the gallery on screen.
    fn gallery_search(&self) -> &'static str {
        if self.images.is_some() {
            PICK_SEARCH
        } else {
            SEARCH
        }
    }

    /// The page reads the library and the size limit. `shown`: it is the page on screen.
    pub fn open_files(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown && !self.inputs.contains_key(SEARCH) {
            self.input_set(SEARCH, "", false);
        }
        self.load_files(cx);
    }

    /// Reads the library again.
    fn load_files(&mut self, cx: &mut Context<Self>) {
        if self.remote() {
            // The Host's own library: this computer's cache is not read.
            let Some(c) = self.host_data() else {
                return;
            };
            return self.bg_host(
                cx,
                c,
                |c| async move { data::image_list(&c).await.map_err(data::message) },
                |this, list: Result<Vec<HostCacheImage>, String>, cx| {
                    let Some(st) = this.gallery_mut() else { return };
                    st.limit = None;
                    match list {
                        Ok(list) => {
                            st.list = list.into_iter().map(host_image).collect();
                            st.error = None;
                            let live: HashSet<&str> =
                                st.list.iter().map(|i| i.path.as_str()).collect();
                            st.thumbs.retain(|path, _| live.contains(path.as_str()));
                        }
                        Err(e) => {
                            st.list = Vec::new();
                            st.thumbs.clear();
                            st.error = Some(e);
                        }
                    }
                    this.files_prune();
                    this.images_settle();
                    this.files_thumbs(cx);
                },
            );
        }
        self.bg(
            cx,
            move || {
                let cfg = config::load().unwrap_or_default();
                let limit = cfg.skiff_agent.cache_max_mb();
                let dir = cache::ensure(&cfg);
                let list = dir.map(|d| cache::list(&d)).map_err(|e| format!("{e:#}"));
                (limit, list)
            },
            |this, (limit, list), _| {
                let Some(st) = this.gallery_mut() else { return };
                st.limit = Some(limit);
                match list {
                    Ok(list) => {
                        st.list = list;
                        st.error = None;
                    }
                    Err(e) => {
                        st.list = Vec::new();
                        st.error = Some(e);
                    }
                }
                this.files_prune();
                this.images_settle();
            },
        );
    }

    /// Asks the remote Host for the thumbnails the gallery does not have,
    /// a few at a time, until it has each image's.
    fn files_thumbs(&mut self, cx: &mut Context<Self>) {
        if !self.remote() {
            return;
        }
        let Some(c) = self.host_data() else {
            return;
        };
        let Some(st) = self.gallery_mut() else { return };
        if st.thumbing {
            return;
        }
        let want: Vec<String> = st
            .list
            .iter()
            .filter(|i| is_image(i) && !st.thumbs.contains_key(&i.path))
            .take(THUMBS)
            .map(|i| i.path.clone())
            .collect();
        if want.is_empty() {
            return;
        }
        st.thumbing = true;
        self.bg_host(
            cx,
            c,
            move |c| async move {
                let mut out = Vec::new();
                for path in want {
                    let picture = data::image_thumb(&c, &path, THUMB_PX)
                        .await
                        .ok()
                        .and_then(host_picture);
                    out.push((path, picture));
                }
                out
            },
            |this, out: Vec<(String, Option<Arc<gpui::Image>>)>, cx| {
                let Some(st) = this.gallery_mut() else { return };
                st.thumbing = false;
                st.thumbs.extend(out);
                this.files_thumbs(cx);
            },
        );
    }

    /// The search field keeps its text: it filters, and has nothing to save.
    pub fn commit_files(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// A pick of a size limit, or the Delete that the person confirmed.
    pub fn pick_files(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if key == DELETE {
            return self.files_delete_now(cx);
        }
        // The limit is this computer's setting.
        if key != LIMIT || self.remote() {
            return;
        }
        let Ok(mb) = value.parse::<u32>() else { return };
        self.bg(
            cx,
            move || config::set_skiff_agent(SkiffAgentKey::CacheMaxMb(mb)),
            move |this, done, cx| {
                if let Some(s) = &mut this.settings
                    && done.is_ok()
                {
                    s.files.limit = Some(mb);
                }
                this.files_done(done, cx);
            },
        );
    }

    /// The search field changed: the selection keeps the files that still match.
    pub fn typed_files(&mut self, key: &str, cx: &mut Context<Self>) {
        if key == SEARCH || key == PICK_SEARCH {
            self.files_prune();
            // A new query shows the dialog's gallery from its top.
            if let Some(d) = &self.images {
                let at = d.files.scroll.offset();
                d.files.scroll.set_offset(point(at.x, px(0.)));
            }
            cx.notify();
        }
    }

    /// The count on the page's tab.
    pub fn count_files(&self) -> String {
        self.settings
            .as_ref()
            .map_or(0, |s| s.files.list.len())
            .to_string()
    }

    /// `matches`: every word is in the shown name, the session title, the
    /// project letters or the project name.
    fn file_matches(&self, i: &Image, words: &[String]) -> bool {
        if words.is_empty() {
            return true;
        }
        let project = i.entry.project.as_deref();
        let short = project
            .and_then(|name| self.projects.iter().find(|p| p.name == name))
            .map(|p| p.short.as_str());
        let hay = fold(&format!(
            "{}\n{}\n{}\n{}",
            shown_name(i),
            i.entry.title.as_deref().unwrap_or_default(),
            short.unwrap_or_default(),
            project.unwrap_or_default(),
        ));
        words.iter().all(|w| hay.contains(w.as_str()))
    }

    /// The files that match the search: the pinned ones first, each part newest first.
    fn files_shown(&self) -> Vec<&Image> {
        let Some(st) = self.gallery() else {
            return Vec::new();
        };
        let words = query_words(self.input_text(self.gallery_search()));
        let part = |pinned: bool| st.list.iter().filter(move |i| i.entry.pinned == pinned);
        part(true)
            .chain(part(false))
            .filter(|i| self.file_matches(i, &words))
            .collect()
    }

    /// The selected files, in the order shown.
    fn files_picked(&self) -> Vec<Image> {
        let Some(st) = self.gallery() else {
            return Vec::new();
        };
        self.files_shown()
            .into_iter()
            .filter(|i| st.sel.contains(&i.path))
            .cloned()
            .collect()
    }

    /// The selection drops each file that is not shown now.
    fn files_prune(&mut self) {
        let shown: HashSet<String> = self
            .files_shown()
            .into_iter()
            .map(|i| i.path.clone())
            .collect();
        if let Some(st) = self.gallery_mut() {
            st.sel.retain(|p| shown.contains(p));
            if st.anchor.as_ref().is_some_and(|a| !shown.contains(a)) {
                st.anchor = None;
            }
        }
    }

    /// `click`: a press on a tile, as in a file manager. `add`: with Ctrl or
    /// Cmd. `extend`: with Shift, from the last tile pressed.
    fn files_click(&mut self, path: &str, add: bool, extend: bool) {
        let shown: Vec<String> = self
            .files_shown()
            .into_iter()
            .map(|i| i.path.clone())
            .collect();
        let Some(st) = self.gallery_mut() else { return };
        if extend {
            if !add {
                st.sel.clear();
            }
            let at = |p: &str| shown.iter().position(|x| x == p);
            let Some(to) = at(path) else { return };
            let from = st.anchor.as_deref().and_then(at).unwrap_or(to);
            for p in &shown[from.min(to)..=from.max(to)] {
                st.sel.insert(p.clone());
            }
        } else {
            if add {
                if !st.sel.remove(path) {
                    st.sel.insert(path.to_owned());
                }
            } else {
                st.sel = HashSet::from([path.to_owned()]);
            }
            st.anchor = Some(path.to_owned());
        }
    }

    /// The tiles in the order the gallery shows them, row by row: the
    /// pinned files, then the others.
    fn gallery_rows(&self) -> Vec<Vec<String>> {
        let shown = self.files_shown();
        let cols = self.gallery().map_or(1, |st| st.cols.get().max(1)) as usize;
        let part = |pinned: bool| -> Vec<String> {
            shown
                .iter()
                .filter(|i| i.entry.pinned == pinned)
                .map(|i| i.path.clone())
                .collect()
        };
        let mut rows = Vec::new();
        for list in [part(true), part(false)] {
            rows.extend(list.chunks(cols).map(<[String]>::to_vec));
        }
        rows
    }

    /// A key moved the current tile to `to`. `extend`: with Shift, the
    /// selection runs from the anchor to it.
    fn files_move(&mut self, order: &[String], to: &str, extend: bool) {
        let Some(st) = self.gallery_mut() else { return };
        st.now = Some(to.to_owned());
        let at = |p: &str| order.iter().position(|x| x == p);
        let from = st.anchor.as_deref().and_then(at);
        match (extend, from, at(to)) {
            (true, Some(a), Some(b)) => {
                st.sel = order[a.min(b)..=a.max(b)].iter().cloned().collect();
            }
            _ => {
                st.sel = HashSet::from([to.to_owned()]);
                st.anchor = Some(to.to_owned());
            }
        }
        st.follow.set(true);
    }

    /// A key while the gallery has the keys, as the desktop gallery takes
    /// them. False: the key is not the gallery's.
    pub fn files_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = &self.settings else {
            return false;
        };
        if s.tab != Tab::Files || s.stops.at() != At::Stop(GRID.to_owned()) {
            return false;
        }
        self.gallery_key(key, m, window, cx)
    }

    /// A key of the gallery, in Settings and in the Files dialog. In the
    /// dialog, Enter inserts and Left stays in the gallery.
    fn gallery_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pick = self.images.is_some();
        let Some(st) = self.gallery() else {
            return false;
        };
        let (main, other) = if cfg!(target_os = "macos") {
            (m.platform, m.control)
        } else {
            (m.control, m.platform)
        };
        if m.alt || other {
            return false;
        }
        let now = st.now.clone();
        let rows = self.gallery_rows();
        let order: Vec<String> = rows.iter().flatten().cloned().collect();
        if main {
            if key != "a" || m.shift {
                return false;
            }
            if let Some(st) = self.gallery_mut() {
                st.sel = order.into_iter().collect();
            }
            return true;
        }
        let now = now.filter(|n| order.contains(n));
        let Some(now) = now.or_else(|| order.first().cloned()) else {
            return false;
        };
        let at = order.iter().position(|p| *p == now).unwrap_or(0);
        let row = rows.iter().position(|r| r.contains(&now)).unwrap_or(0);
        let col = rows[row].iter().position(|p| *p == now).unwrap_or(0);
        match key {
            // Left from the first column goes back to the tab.
            "left" if col == 0 && !m.shift && pick => {}
            "left" if col == 0 && !m.shift => self.stops_to_tab(),
            "left" | "right" => {
                let to = if key == "left" {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(order.len() - 1)
                };
                self.files_move(&order, &order[to], m.shift);
            }
            // Up from the top row goes back to the search field.
            "up" if row == 0 && !m.shift && pick => {
                self.input_focus = Some(PICK_SEARCH.to_owned());
            }
            "up" if row == 0 && !m.shift => self.stops_go_to(SEARCH),
            "up" | "down" => {
                let to = if key == "up" {
                    row.checked_sub(1)
                } else {
                    Some(row + 1)
                };
                if let Some(r) = to.and_then(|r| rows.get(r)) {
                    let to = r[col.min(r.len() - 1)].clone();
                    self.files_move(&order, &to, m.shift);
                }
            }
            "space" => {
                if let Some(st) = self.gallery_mut() {
                    if !st.sel.remove(&now) {
                        st.sel.insert(now.clone());
                    }
                    st.anchor = Some(now.clone());
                    st.now = Some(now);
                }
            }
            "enter" if pick => self.files_insert(window, cx),
            "enter" => self.files_open(cx),
            "i" if !m.shift => self.files_insert(window, cx),
            "p" if !m.shift => self.files_pin(cx),
            "c" if !m.shift => self.files_copy(cx),
            "delete" => self.files_delete(cx),
            _ => return false,
        }
        true
    }

    /// Esc on the Files page with files selected: the selection goes, and Settings stays.
    pub fn esc_files(&mut self) -> bool {
        let Some(s) = self.settings.as_mut() else {
            return false;
        };
        let used = s.tab == Tab::Files && !s.files.sel.is_empty();
        if used {
            s.files.sel.clear();
        }
        used
    }

    /// An edit ended: its fault shows, and the library reads again.
    fn files_done(&mut self, done: anyhow::Result<()>, cx: &mut Context<Self>) {
        if let Some(st) = self.gallery_mut() {
            st.fault = done.err().map(|e| format!("{e:#}"));
        }
        self.load_files(cx);
    }

    /// Open: each selected file opens in its app.
    fn files_open(&mut self, cx: &mut Context<Self>) {
        // A remote Host's path names no file of this computer.
        if self.remote() {
            return;
        }
        let paths: Vec<PathBuf> = self
            .files_picked()
            .iter()
            .map(|i| PathBuf::from(&i.path))
            .collect();
        if paths.is_empty() {
            return;
        }
        self.bg(
            cx,
            move || paths.into_iter().try_for_each(open_file),
            |this, done: anyhow::Result<()>, _| {
                if let Some(st) = this.gallery_mut() {
                    st.fault = done.err().map(|e| format!("{e:#}"));
                }
            },
        );
    }

    /// Copy path: the paths go to the clipboard, one for each line.
    fn files_copy(&mut self, cx: &mut Context<Self>) {
        let paths: Vec<String> = self.files_picked().into_iter().map(|i| i.path).collect();
        if !paths.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\n")));
        }
    }

    /// The pane Insert types into: the focused one, while its program runs.
    /// In the Files dialog: the pane that had the keys when the dialog opened.
    fn files_target(&self) -> Option<usize> {
        let id = match &self.images {
            Some(d) => d.target.as_deref()?,
            None => self.active.as_deref()?,
        };
        let i = self.find(id)?;
        (!self.screens[i].exited).then_some(i)
    }

    /// Insert: Settings closes, the paths go into the pane as a paste, and
    /// the files go to the top of the library with that session.
    fn files_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.files_target() else {
            return;
        };
        let sel = self.files_picked();
        if sel.is_empty() {
            return;
        }
        let s = &self.screens[at];
        let id = s.info.id.clone();
        let who = Who {
            session: id.clone(),
            title: s.name(),
            project: self
                .session_place(&s.info)
                .map(|p| self.projects[p.project].name.clone()),
        };
        let paths: Vec<PathBuf> = sel.iter().map(|i| PathBuf::from(&i.path)).collect();
        let text: String = sel
            .iter()
            .map(|i| format!("{} ", quote_word(&i.path)))
            .collect();
        // Close first: the keys go to that pane.
        if self.images.is_some() {
            self.close_images(window, cx);
            self.keys = Keys::Terminal;
        } else {
            self.close_settings(window, cx);
        }
        if let Err(e) =
            self.connection
                .client
                .input_now(&id, text.into_bytes(), true, InputOrigin::Terminal)
        {
            self.error = Some(e.to_string());
        }
        // A remote Host's library is its own cache: its paths went to its own
        // pane as they are, and the Host records the Insert. A failed record
        // costs only the library line.
        if self.remote() {
            if let Some(c) = self.host_data() {
                let paths: Vec<String> = sel.iter().map(|i| i.path.clone()).collect();
                let who = HostWho {
                    session: who.session,
                    title: who.title,
                    project: who.project,
                };
                self.bg_host(
                    cx,
                    c,
                    move |c| async move { data::image_touch(&c, paths, Some(who)).await.is_ok() },
                    |_, _: bool, _| {},
                );
            }
            return;
        }
        self.bg(
            cx,
            move || -> anyhow::Result<()> {
                let dir = cache_dir()?;
                // The first path ends up newest.
                paths
                    .iter()
                    .rev()
                    .try_for_each(|p| cache::record(&dir, p, None, Some(&who)))
            },
            |this, done, _| {
                if let Err(e) = done {
                    this.error = Some(format!("{e:#}"));
                }
            },
        );
    }

    /// Pin, or Unpin when every selected file is pinned.
    fn files_pin(&mut self, cx: &mut Context<Self>) {
        let sel = self.files_picked();
        if sel.is_empty() {
            return;
        }
        let on = !sel.iter().all(|i| i.entry.pinned);
        if self.remote() {
            let Some(c) = self.host_data() else {
                return;
            };
            let paths: Vec<String> = sel.iter().map(|i| i.path.clone()).collect();
            return self.bg_host(
                cx,
                c,
                move |c| async move { data::image_pin(&c, paths, on).await.map_err(data::message) },
                |this, done: Result<(), String>, cx| {
                    this.files_done(done.map_err(anyhow::Error::msg), cx)
                },
            );
        }
        let paths: Vec<PathBuf> = sel.iter().map(|i| PathBuf::from(&i.path)).collect();
        self.bg(
            cx,
            move || -> anyhow::Result<()> {
                let dir = cache_dir()?;
                paths.iter().try_for_each(|p| cache::pin(&dir, p, on))
            },
            |this, done, cx| this.files_done(done, cx),
        );
    }

    /// Delete: one file goes at once. Two or more ask first.
    fn files_delete(&mut self, cx: &mut Context<Self>) {
        let sel = self.files_picked();
        if sel.len() < 2 {
            return self.files_delete_now(cx);
        }
        let pinned = sel.iter().filter(|i| i.entry.pinned).count();
        let bytes: u64 = sel.iter().map(|i| i.size).sum();
        let mut body = i18n::fill(i18n::tr("images.deleteBody"), &[("images", &files_text(sel.len())), ("size", &size_text(bytes))]);
        if pinned > 0 {
            body.push('\n');
            body.push_str(&i18n::tn("images.pinnedOf", pinned, &[]));
        }
        self.confirm = Some(Confirm {
            title: i18n::tn("images.deleteTitle", sel.len(), &[]),
            body,
            action: i18n::tr("images.delete").to_owned(),
            act: Act::Pick(DELETE.to_owned(), String::new()),
        });
    }

    /// The selected files go from the page at once, then from the cache.
    fn files_delete_now(&mut self, cx: &mut Context<Self>) {
        let sel = self.files_picked();
        if sel.is_empty() {
            return;
        }
        let gone: HashSet<String> = sel.into_iter().map(|i| i.path).collect();
        if let Some(st) = self.gallery_mut() {
            st.list.retain(|i| !gone.contains(&i.path));
            st.sel.clear();
            st.anchor = None;
        }
        self.images_settle();
        if self.remote() {
            // The Host deletes from its own cache.
            let Some(c) = self.host_data() else {
                return;
            };
            let paths: Vec<String> = gone.into_iter().collect();
            return self.bg_host(
                cx,
                c,
                move |c| async move { data::image_delete(&c, paths).await.map_err(data::message) },
                |this, done: Result<(), String>, cx| {
                    this.files_done(done.map_err(anyhow::Error::msg), cx)
                },
            );
        }
        self.bg(
            cx,
            move || -> anyhow::Result<()> {
                let dir = cache_dir()?;
                gone.iter()
                    .try_for_each(|p| cache::delete(&dir, &PathBuf::from(p)))
            },
            |this, done, cx| this.files_done(done, cx),
        );
    }

    /// `.img-btn`: a quiet button of the tool row, as high as the row.
    /// With no `run`, it is off limits.
    fn files_btn(
        &self,
        id: &'static str,
        label: AnyElement,
        run: Option<Run>,
        danger: bool,
        cx: &Context<Self>,
    ) -> Button {
        let button = self.quiet_btn(id, label, run.clone(), danger, cx);
        if self.images.is_none() {
            return button;
        }
        let line = self.tokens.text_3;
        // Dialog binds Enter to Confirm before a button sees keydown.
        button
            .focus_visible(move |s| s.border_1().border_color(rgb(line)))
            .when_some(run, |button, run| {
                button.on_action(move |_: &gpui::base::actions::Confirm, window, cx| {
                    run(&ClickEvent::default(), window, cx);
                })
            })
    }

    /// The words of Insert: with a target, "Insert into", the project
    /// letters in their color, then the session's title.
    fn files_insert_label(&self) -> AnyElement {
        let Some(at) = self.files_target() else {
            return div().child(i18n::tr("images.insert")).into_any_element();
        };
        let s = &self.screens[at];
        let project = self
            .session_place(&s.info)
            .map(|p| &self.projects[p.project]);
        div()
            .min_w_0()
            .flex()
            .items_center()
            .child(div().flex_none().mr(px(4.)).child(i18n::tr("images.insertInto").trim_end()))
            .when_some(project, |d, p| {
                d.child(
                    div()
                        .flex_none()
                        .mr(px(5.))
                        .text_size(px(9.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(self.project_color(Some(p))))
                        .child(p.short.clone()),
                )
            })
            .child(div().min_w_0().truncate().child(s.name()))
            .into_any_element()
    }

    /// `.img-tools`: the search, the count, then the actions on the selection.
    fn files_tools(&self, shown: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let Some(st) = self.gallery() else {
            return div().into_any_element();
        };
        let pick = self.images.is_some();
        let search = self.gallery_search();
        let picked = self.files_picked();
        let none = picked.is_empty();
        let words = query_words(self.input_text(search));
        let count = if words.is_empty() {
            st.list.len().to_string()
        } else {
            i18n::fill(i18n::tr("images.countOf"), &[("n", &shown.to_string()), ("total", &st.list.len().to_string())])
        };
        let look = Look {
            mono: false,
            size: 13.,
            medium: false,
        };
        // An empty library has nothing to search.
        let field = if st.list.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .text_color(rgb(t.text_dim))
                .child(i18n::tr("images.search"))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .relative()
                .flex()
                .items_center()
                .map(|d| {
                    if !pick {
                        return d.child(self.stop(SEARCH, Kind::Field, 4., 6., cx));
                    }
                    // The dialog's field shows its line while it has the keys.
                    d.when(self.input_focused(search), |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(4.))
                                .bottom(px(4.))
                                .left(px(-8.))
                                .right(px(0.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(t.text_3)),
                        )
                    })
                })
                .child(self.input_el(search, look, t.text, i18n::tr("images.search"), window, cx))
                .into_any_element()
        };
        let unpin = !none && picked.iter().all(|i| i.entry.pinned);
        let word = |w: &str| div().child(w.to_owned()).into_any_element();
        let can_edit = !none;
        let can_insert = can_edit && self.files_target().is_some();
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                svg()
                    .path(icons::path("search"))
                    .size(px(14.))
                    .flex_none()
                    .ml(px(16.))
                    .text_color(rgb(t.text_3)),
            )
            // The field keeps the room of its word. Its text stays on one line.
            .child(
                div()
                    .flex_1()
                    .min_w(px(SEARCH_MIN))
                    .h_full()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .whitespace_nowrap()
                    .child(field),
            )
            .child(
                div()
                    .flex_none()
                    .when(none, |d| d.pr(px(16.)))
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .whitespace_nowrap()
                    .child(count),
            )
            // In a narrow page the selected count truncates, with Insert.
            .when(!none, |d| {
                d.child(
                    div()
                        .flex_shrink(1.)
                        .min_w_0()
                        .pl(px(3.))
                        .pr(px(16.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(format!("· {}", i18n::arg("images.selected", "n", picked.len()))),
                )
            })
            // The dialog has no Open: Enter and a double-click insert there.
            // Open starts an app of this computer on a file of this computer.
            .when(!pick && !self.remote(), |d| {
                d.child(self.files_btn(
                    "files-open",
                    word(i18n::tr("menu.open")),
                    (can_edit).then(|| {
                        Self::press(cx, |this, _, _, cx| {
                            this.files_open(cx);
                            cx.notify();
                        })
                    }),
                    false,
                    cx,
                ))
            })
            .child(
                self.files_btn(
                    "files-insert",
                    self.files_insert_label(),
                    can_insert.then(|| {
                        Self::press(cx, |this, _, window, cx| {
                            this.files_insert(window, cx);
                            cx.notify();
                        })
                    }),
                    false,
                    cx,
                )
                .max_w(px(300.))
                // In a narrow page the session's title truncates first.
                .flex_shrink(1.)
                .min_w_0()
                .overflow_hidden(),
            )
            .child(self.files_btn(
                "files-pin",
                word(if unpin { i18n::tr("images.unpin") } else { i18n::tr("images.pin") }),
                (can_edit).then(|| {
                    Self::press(cx, |this, _, _, cx| {
                        this.files_pin(cx);
                        cx.notify();
                    })
                }),
                false,
                cx,
            ))
            .child(self.files_btn(
                "files-copy",
                word(i18n::tr("menu.copyPath")),
                (!none).then(|| {
                    Self::press(cx, |this, _, _, cx| {
                        this.files_copy(cx);
                        cx.notify();
                    })
                }),
                false,
                cx,
            ))
            .child(self.files_btn(
                "files-delete",
                word(i18n::tr("images.delete")),
                (can_edit).then(|| {
                    Self::press(cx, |this, _, _, cx| {
                        this.files_delete(cx);
                        cx.notify();
                    })
                }),
                true,
                cx,
            ))
            .into_any_element()
    }

    /// `.lib-sec` in Settings: a 40px band with the section's name and count.
    fn files_section(&self, name: &str, n: usize) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px(px(12.))
            .bg(rgb(t.bg_raised))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.text_2))
                    .child(name.to_owned()),
            )
            .child(div().text_color(rgb(t.text_3)).child(n.to_string()))
            .into_any_element()
    }

    /// `.img-tile`: the picture, then the name and time over the session and size.
    fn files_tile(
        &self,
        i: &Image,
        words: &[String],
        on: bool,
        cur: bool,
        grid_focused: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let lit = Hsla::from(rgb(t.text));
        let path = i.path.clone();
        let spot = self.images.as_ref().map(|d| d.files.spot.clone());
        let picture = if is_image(i) {
            // GPUI applies the intrinsic aspect ratio during layout. Cap the
            // image itself so Contain gets the cell height before clipping.
            div()
                .absolute()
                .top(px(PIC_GAP_Y))
                .left(px(PIC_GAP_X))
                .right(px(PIC_GAP_X))
                .h(px(PIC_ROOM))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                // A remote Host's picture is the bytes it sent, never its path.
                .when(!self.remote(), |d| {
                    d.child(
                        img(PathBuf::from(&i.path))
                            .w_full()
                            .h(px(PIC_ROOM))
                            .max_h(px(PIC_ROOM))
                            .object_fit(ObjectFit::Contain),
                    )
                })
                .when_some(
                    self.gallery()
                        .filter(|_| self.remote())
                        .and_then(|st| st.thumbs.get(&i.path).cloned().flatten()),
                    |d, picture| {
                        d.child(
                            img(picture)
                                .w_full()
                                .h(px(PIC_ROOM))
                                .max_h(px(PIC_ROOM))
                                .object_fit(ObjectFit::Contain),
                        )
                    },
                )
        } else {
            // A file that is not an image: a file outline and its extension.
            let ext = ext_of(i);
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(
                    svg()
                        .path(icons::path("documents-file"))
                        .size(px(40.))
                        .flex_none()
                        .text_color(rgb(t.text_3)),
                )
                .when(!ext.is_empty(), |d| {
                    d.child(
                        div()
                            .font_family("JetBrains Mono")
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_2))
                            .child(ext),
                    )
                })
        };
        // Line 2: the project letters in its color and the session title. Dim once that session ended.
        let session = i.entry.session.as_deref().filter(|s| !s.is_empty());
        let ended = session
            .and_then(|id| self.find(id))
            .is_none_or(|at| self.screens[at].info.state == SessionState::Done);
        let project = i
            .entry
            .project
            .as_deref()
            .and_then(|name| self.projects.iter().find(|p| p.name == name));
        let who = div()
            .min_w_0()
            .flex()
            .items_center()
            .text_size(px(11.))
            .text_color(rgb(if ended { t.text_dim } else { t.text_3 }))
            .when(session.is_some(), |d| {
                d.when_some(project, |d, p| {
                    d.child(
                        div()
                            .flex_none()
                            .mr(px(5.))
                            .text_size(px(9.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(self.project_color(Some(p))))
                            .when(ended, |d| d.opacity(0.6))
                            .child(marked(&p.short, words, lit)),
                    )
                })
                .child(div().min_w_0().truncate().child(marked(
                    i.entry.title.as_deref().unwrap_or_default(),
                    words,
                    lit,
                )))
            });
        let small = |text: String, line: f32| {
            div()
                .h(px(line))
                .flex()
                .items_center()
                .font_family("JetBrains Mono")
                .text_size(px(11.))
                .line_height(px(line))
                .text_color(rgb(t.text_dim))
                .whitespace_nowrap()
                .child(text)
        };
        // `.img-cap`: two columns. The name and the session have the room
        // that the time and the size leave. The size ends at the right edge.
        let caption = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(17.))
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(rgb(t.text))
                            .child(marked(&shown_name(i), words, lit)),
                    )
                    .child(who.h(px(14.)).line_height(px(14.))),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .child(small(compact_when(i.entry.at), 17.))
                    .child(small(size_text(i.size), 14.).justify_end()),
            );
        div()
            .id(SharedString::from(format!("file:{}", i.path)))
            .role(gpui::Role::ListBoxOption)
            .aria_label(shown_name(i))
            .aria_selected(on)
            .when(cur, |d| d.aria_active_descendant())
            .relative()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_r_1()
            .border_b_1()
            .border_color(rgb(t.rule))
            .map(|d| {
                if on {
                    d.bg(t.row_sel())
                } else {
                    d.bg(rgb(t.bg))
                        .hover(|s| s.bg(rgb(mix(t.bg, t.text, 0.06))))
                }
            })
            .child(
                div()
                    .relative()
                    .h(px(PIC_H))
                    .flex_none()
                    .overflow_hidden()
                    .bg(rgb(if on {
                        mix(t.bg_deep, t.sel_bar, 0.08)
                    } else {
                        t.bg_deep
                    }))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(picture),
            )
            .child(caption)
            // Measure and ring the current tile. The list tracks the handle.
            .when(cur && self.images.is_none(), |d| {
                d.child(self.stop_made(GRID, Kind::Press, 0., 0., cx).0)
            })
            // In the dialog: the gallery scrolls to the current tile, and
            // the tile shows a line while the gallery has the keys.
            .when_some(spot.filter(|_| cur), |d, spot| {
                d.child(
                    canvas(move |at, _, _| spot.set(at), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .when(grid_focused, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .border_1()
                            .border_color(rgb(t.text_3)),
                    )
                })
            })
            // The selection mark, as in the tree.
            .when(on, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(rgb(t.sel_bar)),
                )
            })
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                // The scroll area under the tile clears the selection: the press stops here.
                cx.stop_propagation();
                if let Some(d) = &this.images {
                    d.grid.focus(window, cx);
                } else {
                    this.stop_take(GRID);
                }
                if let Some(st) = this.gallery_mut() {
                    st.now = Some(path.clone());
                }
                let m = e.modifiers();
                if e.click_count() >= 2 {
                    // The first click of the two selected the tile.
                    let picked = this.gallery().is_some_and(|st| st.sel.contains(&path));
                    if !picked {
                        this.files_click(&path, false, false);
                    }
                    // In the dialog a double-click inserts.
                    if this.images.is_some() {
                        this.files_insert(window, cx);
                    } else {
                        this.files_open(cx);
                    }
                } else {
                    this.files_click(&path, crate::keys::primary_gesture(m), m.shift);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// `.img-grid`: as many columns of 208px or more as the page holds.
    fn files_grid(
        &self,
        part: &[&Image],
        cols: u16,
        now: &str,
        grid_focused: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let sel = self.gallery().map(|st| &st.sel);
        let words = query_words(self.input_text(self.gallery_search()));
        div()
            .grid()
            .grid_cols(cols)
            .flex_none()
            .children(part.iter().map(|i| {
                let on = sel.is_some_and(|s| s.contains(&i.path));
                self.files_tile(i, &words, on, i.path == now, grid_focused, cx)
            }))
            .into_any_element()
    }

    /// Size limit: this computer's limit for one cached file.
    fn files_limit_row(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let mb = self.settings.as_ref().and_then(|s| s.files.limit);
        let mut values = LIMITS.to_vec();
        if let Some(mb) = mb.filter(|mb| !LIMITS.contains(mb)) {
            values.push(mb);
            values.sort_unstable();
        }
        // Not read yet: the picker does not open.
        let options: Vec<(String, String)> = if mb.is_some() {
            values
                .into_iter()
                .map(|n| (n.to_string(), mb_text(n)))
                .collect()
        } else {
            Vec::new()
        };
        let label = div()
            .px(px(12.))
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_3))
            .child(i18n::tr("images.sizeLimit"))
            .into_any_element();
        let picker = self.set_picker(
            LIMIT,
            i18n::tr("images.sizeLimit"),
            &mb.map(mb_text).unwrap_or_default(),
            false,
            options,
            &mb.map(|n| n.to_string()).unwrap_or_default(),
            cx,
        );
        self.set_row(&limit_cols(width), vec![label, picker, self.cell_none()])
            .into_any_element()
    }

    /// The page: its head, the size limit, the tool row, then the gallery.
    pub fn page_files(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let head = self.set_head(i18n::tr("images.title"), Vec::new(), cx);
        if self.settings.is_none() {
            return vec![head];
        }
        let width = page_width(window);
        let (tools, scroll) = self.gallery_parts(width, window, cx);
        // The limit is this computer's setting: a remote Host's page has no such row.
        if self.remote() {
            return vec![head, tools, scroll];
        }
        vec![head, self.files_limit_row(width, cx), tools, scroll]
    }

    /// The tool row and the gallery, `width` px wide, of Settings or of the Files dialog.
    fn gallery_parts(
        &self,
        width: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let t = self.tokens;
        let pick = self.images.is_some();
        let Some(st) = self.gallery() else {
            return (div().into_any_element(), div().into_any_element());
        };
        let shown = self.files_shown();
        let cols = (((width + 1.) / (TILE_W + 1.)).floor() as u16).max(1);
        let none = |words: &str| {
            div()
                .h(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .px(px(16.))
                .text_size(px(13.))
                .text_color(rgb(t.text_3))
                .child(words.to_owned())
                .into_any_element()
        };
        let mut kids = Vec::new();
        if let Some(e) = &st.fault {
            kids.push(self.set_error(e));
        }
        if let Some(e) = &st.error {
            kids.push(self.set_error(e));
        } else if st.list.is_empty() {
            kids.push(none(i18n::tr("images.none")));
        } else if shown.is_empty() {
            kids.push(none(i18n::tr("images.noMatch")));
        }
        let tools = self.files_tools(shown.len(), window, cx);
        let grid_focused = window.last_input_was_keyboard()
            && self
                .images
                .as_ref()
                .is_some_and(|d| d.grid.is_focused(window));
        let pins: Vec<&Image> = shown.iter().copied().filter(|i| i.entry.pinned).collect();
        let rest: Vec<&Image> = shown.iter().copied().filter(|i| !i.entry.pinned).collect();
        st.cols.set(cols);
        // The current tile, else the first one, has the gallery's keys.
        let now = st
            .now
            .as_deref()
            .filter(|n| shown.iter().any(|i| i.path == *n))
            .or_else(|| pins.first().or(rest.first()).map(|i| i.path.as_str()))
            .unwrap_or_default()
            .to_owned();
        // A key moved the current tile: the gallery shows it after this frame.
        if st.follow.take() {
            let view = cx.entity();
            window.on_next_frame(move |window, cx| {
                view.update(cx, |this, _| {
                    if let Some(d) = &this.images {
                        reveal(&d.files.scroll, d.files.spot.get());
                    } else if let Some(s) = &this.settings {
                        s.stops.reveal_in("files", GRID);
                    }
                });
                window.refresh();
            });
        }
        if !pins.is_empty() {
            kids.push(self.files_section(i18n::tr("images.pinned"), pins.len()));
            kids.push(self.files_grid(&pins, cols, &now, grid_focused, cx));
        }
        if !rest.is_empty() {
            if !pins.is_empty() {
                kids.push(self.files_section(i18n::tr("images.recent"), rest.len()));
            }
            kids.push(self.files_grid(&rest, cols, &now, grid_focused, cx));
        }
        let scroll = div()
            .id("files-scroll")
            .flex()
            .flex_col()
            .children(kids)
            // A press on the ground of the gallery clears the selection.
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(st) = this.gallery_mut()
                    && !st.sel.is_empty()
                {
                    st.sel.clear();
                    cx.notify();
                }
            }));
        let frame = div().flex_1().min_h_0();
        let scroll = if pick {
            // The dialog has its own scroll: Settings is not open under it.
            frame
                .relative()
                .flex()
                .flex_col()
                .child(
                    scroll
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&st.scroll),
                )
                .child(self.overlay_scrollbar(&st.scroll))
        } else {
            self.set_scroller("files", frame, scroll)
        };
        // Keep focus on the list. The active option can move independently
        // of the selection, and Space must not synthesize a tile click.
        let list = scroll
            .id("files-list")
            .role(gpui::Role::ListBox)
            .aria_label(i18n::tr("images.title"))
            .a11y_synthetic_children(|tree| tree.parent_node().set_multiselectable())
            .when(!shown.is_empty(), |list| {
                if let Some(d) = &self.images {
                    list.track_focus(&d.grid)
                } else if let Some(s) = &self.settings {
                    list.track_focus(&s.stops.handle(GRID, cx).tab_stop(true))
                } else {
                    list
                }
            });
        (tools, list.into_any_element())
    }
}

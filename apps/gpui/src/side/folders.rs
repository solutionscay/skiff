//! The Projects and fleet + on a remote Host. Paths here are Host strings.
//! Only the service that opened the picker can list, inspect or change them.
use crate::i18n;
use gpui::{prelude::*, *};
use skiff_client::host::{HostConnection, data};
use skiff_host_api::{Capability, Error, FolderListing, FolderPlaces, HostFolder, ProjectEdit};
use std::{rc::Rc, sync::Arc, time::Duration};

use crate::{
    Keys, Workspace, icons,
    inputs::Look,
    prompt::{self, Ask, FIELD, Prompt},
    tree::rgba_of,
};

#[derive(Default)]
pub struct Picker {
    source: Option<Arc<HostConnection>>,
    request: Rc<()>,
    instance: Rc<()>,
    fleet: Option<String>,
    home: String,
    places: Option<FolderPlaces>,
    place: &'static str,
    dir: Option<FolderListing>,
    hidden: bool,
    lit: usize,
    checked: Option<HostFolder>,
    mode: Mode,
    scroll: ScrollHandle,
    filtered: bool,
}

#[derive(Default, PartialEq)]
enum Mode {
    #[default]
    Browse,
    New,
    Init(String),
}

fn place_label(place: &str) -> &'static str {
    match place {
        "Home" => i18n::tr("picker.home"),
        "Recent" => i18n::tr("picker.recent"),
        "Git repos" => i18n::tr("picker.repos"),
        _ => "",
    }
}

fn name(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("/")
}

impl Picker {
    fn paths(&self, filter: &str) -> Vec<String> {
        let q = filter.trim().to_lowercase();
        let mut list: Vec<_> = if let Some(d) = &self.dir {
            d.entries
                .iter()
                .map(|e| format!("{}/{}", d.real.trim_end_matches('/'), e.name))
                .collect()
        } else if let Some(p) = &self.places {
            if self.place == "Recent" {
                p.recent.clone()
            } else {
                p.repos.iter().map(|r| r.path.clone()).collect()
            }
        } else {
            vec![]
        };
        if !q.is_empty() {
            list.retain(|path| name(path).to_lowercase().contains(&q));
        }
        list
    }

    fn target(&self, filter: &str) -> Option<String> {
        self.paths(filter)
            .get(self.lit)
            .cloned()
            .or_else(|| self.dir.as_ref().map(|d| d.real.clone()))
    }
}

impl Workspace {
    fn picker(&self) -> Option<&Picker> {
        match &self.prompt.as_ref()?.ask {
            Ask::HostFolder(p) => Some(p),
            _ => None,
        }
    }

    fn picker_mut(&mut self) -> Option<&mut Picker> {
        match &mut self.prompt.as_mut()?.ask {
            Ask::HostFolder(p) => Some(p),
            _ => None,
        }
    }

    pub(crate) fn pick_host_project(&mut self, fleet: Option<String>, cx: &mut Context<Self>) {
        let host = self.shown_host_name();
        let Some(c) = self.connection.data.clone().filter(|c| !c.is_closed()) else {
            self.error = Some(i18n::arg("picker.noService", "host", &host));
            self.connection.picker_fault = self.error.clone();
            return;
        };
        if c.hello().require(&Capability::folders()).is_err()
            || c.hello().require(&Capability::project_config()).is_err()
        {
            self.error = Some(i18n::arg("picker.tooOld", "host", &host));
            self.connection.picker_fault = self.error.clone();
            return;
        }
        self.open_prompt(Prompt {
            ask: Ask::HostFolder(Box::new(Picker {
                source: Some(c),
                fleet,
                ..Default::default()
            })),
            allow_empty: true,
            ..Default::default()
        });
        self.pick_request(
            cx,
            |c| async move {
                let places = data::folder_places(&c).await.ok();
                Ok((data::folder_home(&c).await?, places))
            },
            |this, (home, places), cx| {
                let p = this.picker_mut().unwrap();
                p.home = home.clone();
                p.places = places;
                let scanning = p.places.as_ref().is_some_and(|x| x.scanning);
                if p.places.as_ref().is_some_and(|x| !x.repos.is_empty()) {
                    p.place = "Git repos";
                    this.pick_light(0, cx);
                } else {
                    this.pick_dir(home, None, None, cx);
                }
                if scanning {
                    this.pick_scan(cx);
                }
            },
        );
    }

    /// Place scans run independently of navigation and stop when the dialog closes.
    fn pick_scan(&self, cx: &mut Context<Self>) {
        let Some(p) = self.picker() else { return };
        let Some(source) = p.source.clone() else {
            return;
        };
        let instance = p.instance.clone();
        let route = self.hosts.generation;
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            for _ in 0..12 {
                cx.background_executor()
                    .timer(Duration::from_millis(600))
                    .await;
                let active = |v: &Workspace| {
                    v.hosts.generation == route
                        && v.picker()
                            .is_some_and(|p| Rc::ptr_eq(&p.instance, &instance))
                        && v.connection.same_data(&Some(source.clone()))
                };
                if !matches!(this.update(cx, |v, _| active(v)), Ok(true)) {
                    break;
                }
                let c = source.clone();
                let Ok(Ok(places)) = rt.spawn(async move { data::folder_places(&c).await }).await
                else {
                    break;
                };
                let scanning = places.scanning;
                let _ = this.update(cx, |v, cx| {
                    if !active(v) || v.prompt.as_ref().is_some_and(|x| x.busy) {
                        return;
                    }
                    let q = v.input_text(FIELD).to_string();
                    let p = v.picker_mut().unwrap();
                    if p.mode != Mode::Browse {
                        return;
                    }
                    let old = p.target(&q);
                    p.places = Some(places);
                    if p.dir.is_none() {
                        let i = old
                            .and_then(|path| p.paths(&q).iter().position(|x| *x == path))
                            .unwrap_or(0);
                        v.pick_light(i, cx);
                        cx.notify();
                    }
                });
                if !scanning {
                    break;
                }
            }
        })
        .detach();
    }

    /// A later pick or a new dialog invalidates older reads.
    fn pick_request<T: Send + 'static, F: Future<Output = Result<T, Error>> + Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        run: impl FnOnce(Arc<HostConnection>) -> F,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let Some(p) = self.picker_mut() else { return };
        let Some(c) = p.source.clone() else { return };
        p.request = Rc::new(());
        let request = p.request.clone();
        if !self.connection.same_data(&Some(c.clone())) {
            self.close_prompt();
            self.error = Some(i18n::arg("sidebar.waitingFor", "host", &self.shown_host_name()));
            return;
        }
        let rt = self.rt.clone();
        let task = run(c.clone());
        self.bg(
            cx,
            move || rt.block_on(task),
            move |this, result, cx| {
                if !this
                    .picker()
                    .is_some_and(|p| Rc::ptr_eq(&p.request, &request))
                {
                    return;
                }
                if !this.connection.same_data(&Some(c)) {
                    this.close_prompt();
                    this.error = Some(i18n::arg("sidebar.waitingFor", "host", &this.shown_host_name()));
                    return;
                }
                let prompt = this.prompt.as_mut().unwrap();
                prompt.busy = false;
                match result {
                    Ok(value) => done(this, value, cx),
                    Err(e) => {
                        let host = this.shown_host_name();
                        let text = match e {
                            Error::Permission { .. } => {
                                i18n::arg("picker.denied", "host", &host)
                            }
                            Error::NotFound { .. } => {
                                i18n::arg("picker.gone", "host", &host)
                            }
                            other => data::message(other),
                        };
                        this.prompt.as_mut().unwrap().error = Some(text);
                    }
                }
            },
        );
    }

    fn pick_dir(
        &mut self,
        path: String,
        light: Option<String>,
        filter: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.as_ref().is_some_and(|p| p.busy) {
            return;
        }
        let Some(p) = self.picker() else { return };
        let hidden = p.hidden;
        self.picker_mut().unwrap().checked = None;
        let filtered = filter.is_some();
        self.pick_request(
            cx,
            move |c| async move { data::folder_list(&c, &path, hidden, filter).await },
            move |this, listing, cx| {
                if !filtered {
                    this.input_open(FIELD, "");
                }
                let query = this.input_text(FIELD).to_string();
                let p = this.picker_mut().unwrap();
                p.place = if listing.real == p.home { "Home" } else { "" };
                p.dir = Some(listing);
                p.filtered = filtered;
                let i = light
                    .and_then(|path| p.paths(&query).iter().position(|s| *s == path))
                    .unwrap_or(0);
                this.pick_light(i, cx);
            },
        );
    }

    fn pick_place(&mut self, place: &'static str, cx: &mut Context<Self>) {
        if self.prompt.as_ref().is_some_and(|p| p.busy) {
            return;
        }
        let Some(p) = self.picker_mut() else { return };
        if p.home.is_empty() {
            return;
        }
        if place == "Home" {
            let path = p.home.clone();
            if !path.is_empty() {
                self.pick_dir(path, None, None, cx);
            }
            return;
        }
        p.dir = None;
        p.checked = None;
        p.lit = 0;
        p.place = place;
        self.input_open(FIELD, "");
        self.pick_request(
            cx,
            |c| async move { data::folder_places(&c).await },
            |this, places, cx| {
                this.picker_mut().unwrap().places = Some(places);
                this.pick_light(0, cx);
            },
        );
    }

    pub(crate) fn pick_filter(&mut self, cx: &mut Context<Self>) {
        if self.prompt.as_ref().is_some_and(|p| p.busy) {
            return;
        }
        let Some(p) = self.picker() else { return };
        if p.mode != Mode::Browse || p.home.is_empty() {
            return;
        }
        if let Some(d) = &p.dir
            && (d.truncated || p.filtered)
        {
            let query = self.input_text(FIELD).to_string();
            self.pick_dir(d.real.clone(), None, Some(query), cx);
        } else {
            self.pick_light(0, cx);
        }
    }

    fn pick_light(&mut self, i: usize, cx: &mut Context<Self>) {
        let query = self.input_text(FIELD).to_owned();
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        let Ask::HostFolder(p) = &mut prompt.ask else {
            return;
        };
        if prompt.busy {
            return;
        }
        prompt.error = None;
        p.lit = i;
        p.scroll.scroll_to_item(i);
        p.checked = None;
        p.request = Rc::new(());
        let Some(path) = p.target(&query) else { return };
        let request = p.request.clone();
        let route = self.hosts.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = this.update(cx, |v, cx| {
                if route != v.hosts.generation
                    || !v
                        .picker()
                        .is_some_and(|p| Rc::ptr_eq(&request, &p.request) && p.mode == Mode::Browse)
                {
                    return;
                }
                v.pick_request(
                    cx,
                    move |c| async move { data::project_inspect(&c, &path).await },
                    |this, folder, _| this.picker_mut().unwrap().checked = Some(folder),
                );
            });
        })
        .detach();
    }

    pub(crate) fn pick_key(&mut self, key: &str, m: Modifiers, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.picker() else { return false };
        if self.prompt.as_ref().is_some_and(|x| x.busy) {
            return true;
        }
        if p.mode != Mode::Browse || !self.input_focused(FIELD) {
            return false;
        }
        if p.home.is_empty() {
            return matches!(key, "up" | "down" | "enter");
        }
        let q = self.input_text(FIELD);
        if !matches!(
            key,
            "up" | "down" | "left" | "right" | "enter" | "backspace"
        ) {
            return false;
        }
        let paths = p.paths(q);
        match key {
            "up" => self.pick_light(p.lit.saturating_sub(1), cx),
            "down" => self.pick_light((p.lit + 1).min(paths.len().saturating_sub(1)), cx),
            "enter" if crate::keys::primary_gesture(m) => self.pick_submit(cx),
            "enter" | "right" if key == "enter" || q.is_empty() => {
                if let Some(path) = paths.get(p.lit) {
                    self.pick_dir(path.clone(), None, None, cx);
                }
            }
            "left" | "backspace" if q.is_empty() => {
                if let Some(d) = &p.dir
                    && let Some(parent) = &d.parent
                {
                    self.pick_dir(parent.clone(), Some(d.real.clone()), None, cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn pick_cancel(&mut self) -> bool {
        if self.prompt.as_ref().is_some_and(|p| p.busy) {
            return false;
        }
        let Some(p) = self.picker_mut() else {
            return false;
        };
        if p.mode == Mode::Browse {
            return false;
        }
        p.mode = Mode::Browse;
        let prompt = self.prompt.as_mut().unwrap();
        prompt.error = None;
        let q = std::mem::take(&mut prompt.value);
        self.input_open(FIELD, &q);
        true
    }

    fn pick_mode(&mut self, mode: Mode) {
        let q = self.input_text(FIELD).to_owned();
        let Some(p) = self.picker_mut() else { return };
        p.request = Rc::new(());
        p.mode = mode;
        let prompt = self.prompt.as_mut().unwrap();
        prompt.value = q;
        prompt.error = None;
        if matches!(self.picker().map(|p| &p.mode), Some(Mode::New)) {
            self.input_open(FIELD, "");
        } else {
            self.input_focus = None;
        }
    }

    fn pick_show(&mut self, name: String) {
        self.close_prompt();
        let key = format!("project:{name}");
        self.folds.remove(&key);
        self.current = Some(key);
        self.selected_project = Some(name);
        self.active = None;
        self.group = None;
        self.keys = Keys::Tree;
    }

    pub(crate) fn pick_submit(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.picker() else { return };
        if p.mode == Mode::New {
            let Some(parent) = p.dir.as_ref().map(|d| d.real.clone()) else {
                return;
            };
            let value = self.input_text(FIELD).trim().to_owned();
            let prompt = self.prompt.as_mut().unwrap();
            if matches!(value.as_str(), "" | "." | "..") || value.contains(['/', '\0']) {
                prompt.error = Some(i18n::tr("picker.oneName").into());
                return;
            }
            prompt.busy = true;
            self.pick_request(
                cx,
                move |c| async move {
                    data::folder_create(&c, &parent, &value)
                        .await
                        .map_err(|e| match e {
                            Error::Conflict { .. } => Error::Conflict {
                                message: i18n::arg("picker.exists", "name", &name(&parent)),
                            },
                            Error::Invalid { .. } => Error::Invalid {
                                message: i18n::tr("picker.oneName").into(),
                            },
                            other => other,
                        })
                        .map(|path| (parent, path))
                },
                |this, (parent, path), cx| {
                    this.pick_cancel();
                    this.pick_dir(parent, Some(path), None, cx);
                },
            );
            return;
        }
        let fleet = p.fleet.clone();
        let (path, init) = match &p.mode {
            Mode::Init(path) => (path.clone(), true),
            _ => {
                let Some(path) = p.target(self.input_text(FIELD)) else {
                    return;
                };
                if let Some(folder) = &p.checked {
                    let Some(root) = &folder.root else {
                        return self.pick_mode(Mode::Init(path));
                    };
                    if let Some(project) = self
                        .projects
                        .iter()
                        .find(|x| x.path.to_str() == Some(root.as_str()))
                    {
                        return self.pick_show(project.name.clone());
                    }
                }
                (path, false)
            }
        };
        self.prompt.as_mut().unwrap().busy = true;
        let target = path.clone();
        self.pick_request(
            cx,
            move |c| async move {
                let f = if init {
                    data::project_init(&c, &path).await?
                } else {
                    data::project_inspect(&c, &path).await?
                };
                let Some(root) = f.root else { return Ok(None) };
                if let Some(message) = f.error {
                    return Err(Error::Invalid { message });
                }
                let (projects, rev) = data::project_rows(&c).await?;
                if let Some(project) = projects.iter().find(|x| x.path == root && !x.closed) {
                    return Ok(Some(project.name.clone()));
                }
                let rev = rev.ok_or(Error::UnsupportedCapability {
                    capability: Capability::project_config(),
                })?;
                let (project, rev) = data::project_add(
                    &c,
                    &rev,
                    &root,
                    Some(f.name),
                    (!f.short.is_empty()).then_some(f.short),
                    None,
                )
                .await?;
                if let Some(fleet) = fleet {
                    data::project_edit(&c, &rev, &project.name, ProjectEdit::Fleet { fleet })
                        .await?;
                }
                Ok(Some(project.name))
            },
            move |this, result, _| match result {
                Some(name) => this.pick_show(name),
                None => this.pick_mode(Mode::Init(target)),
            },
        );
    }

    pub(crate) fn pick_unavailable(&self) -> bool {
        self.picker()
            .is_some_and(|p| p.mode == Mode::Browse && p.target(self.input_text(FIELD)).is_none())
    }

    pub(crate) fn pick_new_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let p = self.picker()?;
        if p.mode != Mode::Browse {
            return None;
        }
        let t = self.tokens;
        Some(
            prompt::foot_button("pick-new", "pick.new", i18n::tr("picker.newFolder"), t, cx)
                .disabled(p.dir.is_none() || self.prompt.as_ref()?.busy)
                .bg(t.btn_fill())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pick_mode(Mode::New);
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn pick_view(&self, p: &Picker, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let host = self.shown_host_name();
        let prompt = self.prompt.as_ref().unwrap();
        let q = self.input_text(FIELD);
        let input = |hint: &str| {
            self.input_el(
                FIELD,
                Look {
                    mono: false,
                    size: 13.,
                    medium: false,
                },
                t.text,
                hint,
                window,
                cx,
            )
        };
        if p.mode != Mode::Browse {
            let (title, content, action) = match &p.mode {
                Mode::Init(path) => (
                    i18n::arg("project.initTitle", "name", &name(path)),
                    self.dialog_body(&i18n::fill(i18n::tr("project.initBody"), &[("path", &path.to_string()), ("host", &host.to_string())])),
                    i18n::tr("project.initAction"),
                ),
                _ => (
                    i18n::arg("picker.newFolderTitle", "name", p.dir.as_ref().map_or("", |d| name(&d.real))),
                    self.field_box("pick-name", FIELD)
                        .mx(px(20.))
                        .mt(px(16.))
                        .child(input(i18n::tr("picker.namePlaceholder")))
                        .into_any_element(),
                    i18n::tr("picker.create"),
                ),
            };
            let mut body = vec![content];
            if let Some(error) = &prompt.error {
                body.push(self.dialog_error(error).into_any_element());
            }
            return self.dialog(title, body, action.into(), prompt.busy, cx);
        }
        let mut crumbs = div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .px(px(14.))
            .items_center();
        let mut parts = vec![(host.clone(), "/".to_owned())];
        if let Some(d) = &p.dir {
            let mut path = String::new();
            for part in d.real.split('/').filter(|s| !s.is_empty()) {
                path.push('/');
                path.push_str(part);
                parts.push((part.to_owned(), path.clone()));
            }
        } else {
            parts.push((place_label(p.place).to_string(), String::new()));
        }
        let last = parts.len() - 1;
        for (i, (word, path)) in parts.into_iter().enumerate() {
            if i > 0 {
                crumbs = crumbs.child(div().text_color(rgb(t.text_dim)).child("›"));
            }
            let enabled = !path.is_empty();
            let group = SharedString::from(format!("pick-crumb-{i}"));
            crumbs = crumbs.child(
                gpui::base::Button::new(("pick-crumb", i))
                    .focusable(false)
                    .accessibility_label(word.clone())
                    .disabled(!enabled)
                    .group(group.clone())
                    .min_w_0()
                    .px(px(2.))
                    .h(px(24.))
                    .text_size(px(13.))
                    .when(i == last, |b| b.font_weight(FontWeight::SEMIBOLD).text_color(rgb(t.text)))
                    .when(i != last, |b| b.cursor_pointer())
                    .child(
                        div()
                            .id("fill")
                            .min_w_0()
                            .h_full()
                            .px(px(4.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .when(enabled, |d| {
                                d.group_hover(group.clone(), |s| s.bg(t.btn_fill()).text_color(rgb(t.text)))
                                    .group_active(group, |s| s.bg(rgba_of(t.text, 0.14)))
                            })
                            .child(div().min_w_0().truncate().child(word)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_dir(path.clone(), None, None, cx)
                    })),
            );
        }
        let view = cx.entity();
        let bar = div()
            .flex()
            .items_center()
            .h(px(40.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(crumbs)
            .child(
                gpui::base::Toggle::new("pick-hidden")
                    .pressed(p.hidden)
                    .accessibility_label(i18n::tr("picker.hiddenTip"))
                    .track_focus(&prompt::stop("pick.hidden", cx))
                    .px(px(12.))
                    .h_full()
                    .text_size(px(12.))
                    .cursor_pointer()
                    .styles(|s| s.pressed(|s| s.bg(t.btn_fill())))
                    .child(i18n::tr("picker.hidden"))
                    .on_change(move |hidden, _, _, cx| {
                        view.update(cx, |this, cx| {
                            let q = this.input_text(FIELD).to_string();
                            if let Some(p) = this.picker_mut() {
                                p.hidden = hidden;
                                if let Some(d) = &p.dir {
                                    let path = d.real.clone();
                                    let light = p.target(&q);
                                    this.pick_dir(path, light, Some(q), cx);
                                }
                            }
                            cx.notify();
                        });
                    }),
            )
            .child(
                self.field_box("pick-filter", FIELD)
                    .w(px(200.))
                    .h_full()
                    .flex_none()
                    .child(input(i18n::tr("picker.filter"))),
            );
        let mut places = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(140.))
            .py(px(6.))
            .border_r_1()
            .border_color(rgb(t.rule));
        for place in ["Home", "Recent", "Git repos"] {
            places = places.child(
                gpui::base::Button::new(place)
                    .focusable(false)
                    .accessibility_label(place_label(place))
                    .justify_start()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_2))
                    .h(px(20.))
                    .px(px(16.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(t.bg_raised)))
                    .when(p.place == place, |d| {
                        d.font_weight(FontWeight::SEMIBOLD).text_color(rgb(t.text))
                    })
                    .child(place_label(place))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_place(place, cx);
                        cx.notify();
                    })),
            );
        }
        let paths = p.paths(q);
        let active = p.lit;
        let mut rows = div()
            .id("pick-folders")
            .role(gpui::Role::ListBox)
            .aria_label(i18n::tr("picker.folders"))
            .when(active < paths.len(), |d| {
                // The filter owns focus and is a sibling of the list.
                d.a11y_synthetic_children(move |builder| {
                    let list = builder.parent_node();
                    if let Some(&option) = list.children().get(active) {
                        list.set_active_descendant(option);
                    }
                })
            })
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&p.scroll)
            .py(px(6.));
        let pc = self.project_color(None);
        if paths.is_empty() && (p.place != "Git repos" || !q.is_empty()) {
            rows = rows.child(div().px(px(16.)).text_color(rgb(t.text_dim)).child(
                if p.dir.is_some() && q.is_empty() {
                    i18n::tr("picker.noFolders")
                } else {
                    i18n::tr("picker.noMatch")
                },
            ));
        }
        let mut entries = p.dir.as_ref().into_iter().flat_map(|d| &d.entries);
        let repos: std::collections::HashMap<_, _> = p
            .places
            .iter()
            .flat_map(|places| &places.repos)
            .map(|repo| (repo.path.as_str(), repo))
            .collect();
        for (i, path) in paths.into_iter().enumerate() {
            let repo = if p.dir.is_some() {
                entries
                    .find(|e| e.name == name(&path))
                    .and_then(|e| e.repo.as_ref())
                    .map(|r| (&r.branch, r.last_commit))
            } else {
                repos.get(path.as_str()).map(|r| (&r.branch, r.last_commit))
            };
            let sub = path
                .rsplit_once('/')
                .map_or("", |(s, _)| if s.is_empty() { "/" } else { s })
                .to_owned();
            rows = rows.child(
                div()
                    .id(("pick-row", i))
                    .role(gpui::Role::ListBoxOption)
                    .aria_selected(i == active)
                    .when(i == active, |d| d.aria_active_descendant())
                    .when(window.is_a11y_active(), |d| {
                        let mut label = path.clone();
                        if let Some((branch, stamp)) = repo {
                            let branch = branch.as_deref().unwrap_or(i18n::tr("picker.detached"));
                            label.push_str(&format!(" {branch} {}", when(stamp)));
                        }
                        d.aria_label(label)
                    })
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(20.))
                    .pl(px(12.))
                    .pr(px(16.))
                    .cursor_pointer()
                    .when(i == p.lit, |d| {
                        d.bg(rgba_of(pc, 0.22))
                            .border_l_2()
                            .border_color(rgb(pc))
                            .pl(px(10.))
                            .text_color(rgb(t.text))
                    })
                    .when(i != p.lit, |d| d.hover(|s| s.bg(rgb(t.bg_raised))))
                    .child(
                        svg()
                            .path(icons::path(if repo.is_some() {
                                "code-git-branch"
                            } else {
                                "documents-folder-open"
                            }))
                            .size(px(12.))
                            .flex_none()
                            .text_color(rgb(t.text_dim)),
                    )
                    .child(div().min_w_0().truncate().child(name(&path).to_owned()))
                    .when(p.dir.is_none(), |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(rgb(t.text_dim))
                                .child(sub),
                        )
                    })
                    .when_some(repo, |d, (branch, stamp)| {
                        d.child(div().flex_1())
                            .child(
                                div()
                                    .max_w(px(160.))
                                    .truncate()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(11.))
                                    .text_color(rgb(t.text_3))
                                    .child(branch.clone().unwrap_or_else(|| i18n::tr("picker.detached").into())),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(80.))
                                    .text_right()
                                    .text_size(px(11.))
                                    .text_color(rgb(t.text_dim))
                                    .child(when(stamp)),
                            )
                    })
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        if e.click_count() >= 2 {
                            this.pick_dir(path.clone(), None, None, cx);
                        } else {
                            this.pick_light(i, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        let path = p.target(q).unwrap_or_default();
        let mut note = match &p.dir {
            Some(d) if d.truncated => {
                i18n::fill(i18n::tr("picker.truncated"), &[("host", &host), ("count", "2000")])
            }
            None if p.place == "Git repos" && p.places.as_ref().is_some_and(|x| x.scanning) => {
                i18n::arg("picker.scanning", "host", &host)
            }
            None if p.place == "Git repos"
                && p.places.as_ref().is_some_and(|x| x.repos.is_empty()) =>
            {
                i18n::arg("picker.noRepos", "host", &host)
            }
            _ => String::new(),
        };
        let mut action = i18n::tr("project.add");
        if let Some(f) = &p.checked {
            if f.root.is_none() {
                action = i18n::tr("project.initRepo");
                note = i18n::arg("project.notRepo", "name", &name(&path));
            } else if self
                .projects
                .iter()
                .any(|x| x.path.to_str() == f.root.as_deref())
            {
                action = i18n::tr("project.showIt");
                note = i18n::arg("project.already", "name", &name(&path));
            }
        }
        if let Some(e) = &prompt.error {
            note = e.clone();
        }
        let line = |h| {
            div()
                .h(px(h))
                .flex_none()
                .flex()
                .items_center()
                .px(px(20.))
                .border_b_1()
                .border_color(rgb(t.rule))
                .text_size(px(12.))
        };
        let main = div()
            .h(px(if note.is_empty() { 376. } else { 356. }))
            .min_h_0()
            .flex()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .text_color(rgb(t.text_2))
            .child(places)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .child(rows)
                    .child(self.overlay_scrollbar(&p.scroll)),
            );
        let mut body = vec![bar.into_any_element(), main.into_any_element()];
        if !note.is_empty() {
            body.push(
                line(20.)
                    .text_color(rgb(t.text_2))
                    .child(note)
                    .into_any_element(),
            );
        }
        body.push(
            line(32.)
                .font_family("JetBrains Mono")
                .child(div().min_w_0().truncate().child(path))
                .into_any_element(),
        );
        self.dialog_of(
            i18n::arg("picker.title", "host", &host),
            720.,
            body,
            vec![],
            action.into(),
            prompt.busy,
            cx,
        )
    }
}

fn when(stamp: Option<u64>) -> String {
    let Some(t) = stamp.filter(|t| *t > 0) else {
        return String::new();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let ago = now.saturating_sub(t);
    if ago < 3600 {
        return i18n::tn("disk.agoMin", (((ago + 30) / 60).max(1)) as usize, &[]);
    }
    if ago < 21600 {
        return i18n::tn("disk.agoHours", ((ago + 1800) / 3600) as usize, &[]);
    }
    let local = |s: u64| {
        // SAFETY: localtime_r writes to a private, initialized tm.
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&(s as libc::time_t), &mut tm);
            tm
        }
    };
    let then = local(t);
    let today = local(now);
    if ago >= 2592000 {
        return format!(
            "{}-{:02}-{:02}",
            then.tm_year + 1900,
            then.tm_mon + 1,
            then.tm_mday
        );
    }
    let days = (ago as i64 + today.tm_gmtoff as i64 - then.tm_gmtoff as i64
        + then.tm_hour as i64 * 3600
        + then.tm_min as i64 * 60
        + then.tm_sec as i64)
        / 86400;
    match days {
        0 => i18n::tr("picker.today").into(),
        1 => i18n::tr("picker.yesterday").into(),
        _ => i18n::tn("disk.agoDays", days as usize, &[]),
    }
}

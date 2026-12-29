//! Settings › Hosts, as `appearance/hostList.ts`, `hostForm.ts` and
//! `hostCheck.ts` draw it: the known Hosts with this computer first, the form
//! that adds or edits one, and a Host's check list. The list is this
//! computer's own `hosts.toml`, so the page is the same while any Host shows.
use crate::i18n;
mod recovery;
use crate::{
    hosts::recovery::{self as repair, RowResult},
    i18n::{fill, tr},
};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgb, svg,
};
use skiff_client::host::{
    check::{Fix, Row, State},
    known::KnownHost,
    ssh_config,
};

use super::kit::{Btn, Col};
use crate::{
    Workspace,
    hosts::{Check, Form, Page, store},
    icons,
    prompt::{Ask, Prompt},
    ui::{Act, Confirm, CtxMenu, Entry, Item},
};

/// A column of the Hosts table: a fixed width in px, or a share of the room
/// that is left with its smallest width.
#[derive(Clone, Copy)]
enum Track {
    W(f32),
    Fr(f32, f32),
}

/// `.set-table.g-hosts`: the mark, Name, Server, Skiff, Auto update, State, the menu.
const TRACKS: [Track; 7] = [
    Track::W(40.),
    Track::Fr(1., 160.),
    Track::Fr(1.4, 0.),
    Track::W(170.),
    Track::W(110.),
    Track::W(148.),
    Track::W(40.),
];

/// `.g-pick`: Name, Goes to, the action.
const PICK: [Col; 3] = [Col::W(240.), Col::Grow, Col::W(120.)];
/// `.set-host-field`: the label, then the field.
const FIELD: [Col; 2] = [Col::W(160.), Col::Grow];
/// `.g-check`: the mark, the row's name, what the check found.
const CHECK: [Col; 3] = [Col::W(40.), Col::W(240.), Col::Grow];

/// The fields of the form.
const SERVER: &str = "set.hosts.server";
const NAME: &str = "set.hosts.name";
const USER: &str = "set.hosts.user";
const PORT: &str = "set.hosts.port";
/// The picks of the page: a row's menu and the confirms.
const UPDATE_PICK: &str = "set.hosts.update";
const CHECK_PICK: &str = "set.hosts.check";
const EDIT_PICK: &str = "set.hosts.edit";
const RENAME_PICK: &str = "set.hosts.rename";
const AUTO_PICK: &str = "set.hosts.auto";
const ASK_REMOVE_PICK: &str = "set.hosts.ask-remove";
const REMOVE_PICK: &str = "set.hosts.remove";
const ACCEPT_PICK: &str = "set.hosts.accept";

/// `user@server:port`, as the person typed them.
fn typed(h: &KnownHost) -> String {
    let user = h.user.as_ref().map(|u| format!("{u}@")).unwrap_or_default();
    let port = h.port.map(|p| format!(":{p}")).unwrap_or_default();
    format!("{user}{}{port}", h.destination)
}

impl Form {
    pub fn new(id: Option<String>) -> Self {
        Self {
            id,
            typing: false,
            error: None,
            busy: false,
            line: Default::default(),
            resolved: None,
        }
    }
}

impl Check {
    pub fn new(id: String) -> Self {
        Self {
            id,
            report: None,
            recovery: Default::default(),
            error: None,
            n: 0,
        }
    }
}

impl Workspace {
    /// A 40px row on the Hosts columns. One cell for each column, in order.
    fn hosts_row(&self, cells: Vec<AnyElement>) -> Div {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(13.))
            .children(
                cells
                    .into_iter()
                    .zip(TRACKS)
                    .enumerate()
                    .map(|(i, (cell, track))| {
                        let d = div()
                            .h_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .overflow_hidden();
                        let d = match track {
                            Track::W(w) => d.w(px(w)).flex_none(),
                            Track::Fr(share, least) => {
                                let mut d = d.flex_1().min_w(px(least));
                                d.style().flex_grow = Some(share);
                                d
                            }
                        };
                        d.when(i > 0, |d| d.border_l_1().border_color(rgb(t.rule)))
                            .child(cell)
                    }),
            )
    }

    /// The page reads ssh config for the Add list. Local only.
    pub fn open_hosts(&mut self, shown: bool, cx: &mut Context<Self>) {
        if !shown {
            return;
        }
        self.hosts_reload(cx);
        self.bg(
            cx,
            || dirs::home_dir().map(|home| ssh_config::aliases(&home)),
            |this, aliases, _| this.hosts.aliases = aliases.unwrap_or_default(),
        );
    }

    /// A field of the form gave up the keys: its text stays in the field.
    pub fn commit_hosts(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// The form's text changed: the line under Server follows it, 250 ms
    /// after the last key.
    pub fn typed_hosts(&mut self, key: &str, cx: &mut Context<Self>) {
        if matches!(key, SERVER | USER | PORT) {
            self.host_lookup(cx);
        }
    }

    /// A pick of a row's menu, or the action of a confirm.
    pub fn pick_hosts(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        let id = value.to_owned();
        match key {
            UPDATE_PICK => self.host_check_update(id, false, cx),
            CHECK_PICK => self.host_check(id, cx),
            EDIT_PICK => self.host_form_open(Some(id), cx),
            RENAME_PICK => self.host_ask_rename(&id),
            AUTO_PICK => self.host_flip_auto(&id, cx),
            ASK_REMOVE_PICK => self.host_ask_remove(&id),
            REMOVE_PICK => self.host_remove(&id, cx),
            ACCEPT_PICK => self.host_accept_identity(&id, cx),
            _ => self.host_confirmed(key, value, cx),
        }
    }

    /// The known Hosts and this computer.
    pub fn count_hosts(&self) -> String {
        (self.hosts.known.len() + 1).to_string()
    }

    // ---- The list ----

    /// This window shows the Host, or tries to: its server stays as it is.
    fn host_in_use(&self, id: &str) -> bool {
        self.hosts.up(Some(id)) || self.hosts.attempt_to(Some(id)).is_some()
    }

    /// The row menu: Check, the auto update switch, Edit…, Rename…, Remove….
    fn host_menu(&mut self, id: &str, at: Point<Pixels>) {
        let Some(h) = self.hosts.find(id) else { return };
        let item = |icon: Option<&'static str>, label: &str, key: &str, danger: bool| {
            Entry::Item(Item {
                icon,
                glyph: false,
                flip: false,
                label: label.to_owned(),
                hint: String::new(),
                key: None,
                danger,
                disabled: false,
                act: Act::Pick(key.to_owned(), id.to_owned()),
            })
        };
        let mut entries = vec![item(Some("indicators-check"), i18n::tr("hosts.check"), CHECK_PICK, false)];
        if self.hosts.memo(id).update {
            entries.push(item(
                Some("schedule-refresh-cw"),
                tr("hosts.updateSkiff"),
                UPDATE_PICK,
                false,
            ));
        }
        entries.extend([
            item(
                h.auto_update.then_some("indicators-check"),
                i18n::tr("hosts.colAuto"),
                AUTO_PICK,
                false,
            ),
            item(Some("tools-pencil"), i18n::tr("hosts.edit"), EDIT_PICK, false),
            item(None, i18n::tr("hosts.rename"), RENAME_PICK, false),
            Entry::Sep,
            item(Some("x"), i18n::tr("hosts.remove"), ASK_REMOVE_PICK, true),
        ]);
        self.ctx = Some(CtxMenu {
            title: h.name.clone(),
            entries,
            at,
            pc: self.project_color(None),
            ..Default::default()
        });
    }

    /// Store the Host's auto update preference.
    fn host_flip_auto(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(on) = self.hosts.find(id).map(|h| !h.auto_update) else {
            return;
        };
        let stored = store::set_auto_update(&self.hosts.file(), id, on);
        self.hosts.error = stored.err().map(|e| e.to_string());
        self.hosts_reload(cx);
    }

    fn host_ask_rename(&mut self, id: &str) {
        let Some(h) = self.hosts.find(id) else { return };
        let (name, id) = (h.name.clone(), h.id.clone());
        self.open_prompt(Prompt {
            title: i18n::arg("hosts.renameTitle", "name", &name),
            body: i18n::tr("hosts.renameBody").into(),
            placeholder: i18n::tr("hosts.namePlaceholder").into(),
            action: i18n::tr("hosts.renameAction").into(),
            value: name,
            ask: Ask::Host(id),
            ..Default::default()
        });
    }

    /// The Rename dialog's action. A fault stays in the dialog.
    pub fn host_rename(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        match store::rename(&self.hosts.file(), id, name) {
            Ok(()) => {
                self.close_prompt();
                self.hosts_reload(cx);
            }
            Err(e) => {
                if let Some(p) = &mut self.prompt {
                    p.error = Some(e.to_string());
                }
            }
        }
    }

    /// Remove forgets the Host here. Skiff on the server stays as it is.
    fn host_ask_remove(&mut self, id: &str) {
        let Some(h) = self.hosts.find(id) else { return };
        if self.host_in_use(id) {
            self.hosts.error = Some(i18n::tr("gpui.shownHost").into());
            return;
        }
        self.confirm = Some(Confirm {
            title: i18n::arg("hosts.removeTitle", "name", &h.name),
            body: i18n::arg("hosts.removeKept", "name", &h.name),
            action: i18n::tr("hosts.removeAction").into(),
            act: Act::Pick(REMOVE_PICK.to_owned(), id.to_owned()),
        });
    }

    fn host_remove(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.host_in_use(id) {
            self.hosts.error = Some(i18n::tr("gpui.shownHost").into());
            return;
        }
        let stored = store::remove(&self.hosts.file(), id);
        self.hosts.error = stored.err().map(|e| e.to_string());
        self.hosts_reload(cx);
    }

    /// Dot and word, from the last check or connection in this app run.
    fn host_state_cell(&self, id: Option<&str>) -> AnyElement {
        let t = self.tokens;
        let ok = match id {
            None => Some(true),
            Some(id) if self.hosts.up(Some(id)) => Some(true),
            Some(id) => self.hosts.memo(id).ok,
        };
        let (color, word) = match ok {
            Some(true) => (t.ok, i18n::tr("hosts.connected")),
            Some(false) => (t.error, i18n::tr("hosts.needsAttention")),
            None => (t.text_3, i18n::tr("hosts.notChecked")),
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .child(div().size(px(8.)).flex_none().bg(rgb(color)))
            .child(div().truncate().child(word))
            .into_any_element()
    }

    /// One Host. `None`: this computer, which has nothing to set: no menu
    /// and no press. A Host's row opens its check list. Its other actions
    /// are in the row menu (⋯ and the right button).
    fn host_row(&self, x: Option<&KnownHost>, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let none = || div().into_any_element();
        let shown = self.hosts.shown.as_deref() == x.map(|h| h.id.as_str());
        let lead = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .when(shown, |d| {
                d.child(
                    svg()
                        .path(icons::path("indicators-check"))
                        .size(px(14.))
                        .flex_none()
                        .text_color(rgb(t.text)),
                )
            })
            .into_any_element();
        let name = div()
            .px(px(12.))
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(x.map_or_else(|| self.local_host_name(), |h| h.name.clone()))
            .into_any_element();
        // This computer: the server version. A server: what the last check read.
        let version = match x {
            None => skiff_core::VERSION.to_owned(),
            Some(h) => self
                .hosts
                .memo(&h.id)
                .skiff
                .unwrap_or_else(|| "—".to_owned()),
        };
        let Some(h) = x else {
            return self
                .hosts_row(vec![
                    lead,
                    name,
                    none(),
                    self.cell_mono(version),
                    none(),
                    self.host_state_cell(None),
                    none(),
                ])
                .into_any_element();
        };
        let id = h.id.clone();
        let auto = {
            let id = id.clone();
            let auto_name = i18n::arg("hosts.autoOf", "name", &h.name);
            div()
                .size_full()
                // A press on the switch is the switch's: the row stays as it is.
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    self.set_switch(
                        SharedString::from(format!("host-auto:{id}")),
                        h.auto_update,
                        Some(Box::new(move |this, _, cx| this.host_flip_auto(&id, cx))),
                        cx,
                    )
                    .accessibility_label(auto_name),
                )
                .into_any_element()
        };
        let more = {
            let id = id.clone();
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(self.glyph_btn(
                    SharedString::from(format!("host-more:{id}")),
                    "⋯",
                    i18n::tr("hosts.more"),
                    Some(Self::press(cx, move |this, e: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.host_menu(&id, e.position());
                        cx.notify();
                    })),
                    false,
                    cx,
                ))
                .into_any_element()
        };
        let version = if self.hosts.memo(&id).update {
            let update = id.clone();
            div()
                .w_full()
                .flex()
                .items_center()
                .pr(px(8.))
                .child(div().flex_1().min_w_0().child(self.cell_mono(version)))
                .child(self.set_btn(
                    SharedString::from(format!("host-update:{id}")),
                    tr("hosts.updateShort"),
                    Btn::Std,
                    Some(Self::press(cx, move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.host_check_update(update.clone(), false, cx);
                    })),
                    cx,
                ))
                .into_any_element()
        } else {
            self.cell_mono(version)
        };
        let (open, menu) = (id.clone(), id.clone());
        self.hosts_row(vec![
            lead,
            name,
            self.cell_mono(typed(h)),
            version,
            auto,
            self.host_state_cell(Some(&id)),
            more,
        ])
        .id(SharedString::from(format!("host-row:{id}")))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover()))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.host_check(open.clone(), cx);
            cx.notify();
        }))
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                this.host_menu(&menu, e.position);
                cx.notify();
            }),
        )
        .into_any_element()
    }

    /// The list: its head, the column heads, this computer's row, each Host's row.
    fn hosts_list(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let head =
            |words: &'static str| div().px(px(12.)).truncate().child(words).into_any_element();
        let none = || div().into_any_element();
        let cols = self
            .hosts_row(vec![
                none(),
                head(i18n::tr("hosts.colName")),
                head(i18n::tr("hosts.colServer")),
                head("Skiff"),
                head(i18n::tr("hosts.colAuto")),
                head(i18n::tr("hosts.colState")),
                none(),
            ])
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_3))
            .into_any_element();
        let add = self
            .set_btn(
                "hosts-add",
                i18n::tr("hosts.addSsh"),
                Btn::Go,
                Some(Self::press(cx, |this, _, _, cx| {
                    this.host_form_open(None, cx);
                    cx.notify();
                })),
                cx,
            )
            .into_any_element();
        let mut rows = vec![
            self.set_head(i18n::tr("settings.tab.hosts"), vec![add], cx),
            cols,
            self.host_row(None, cx),
        ];
        rows.extend(self.hosts.known.iter().map(|h| self.host_row(Some(h), cx)));
        if self.hosts.known.is_empty() {
            rows.push(self.set_note(i18n::tr("hosts.none")));
        }
        if let Some(e) = &self.hosts.error {
            rows.push(self.set_error(e));
        }
        rows
    }

    // ---- The form ----

    /// Shows the form: for a new Host, or with the fields of the Host in edit.
    pub fn host_form_open(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let x = id.as_deref().and_then(|id| self.hosts.find(id)).cloned();
        let text = |v: Option<String>| v.unwrap_or_default();
        self.input_set(SERVER, &text(x.as_ref().map(|h| h.destination.clone())), false);
        self.input_set(NAME, &text(x.as_ref().map(|h| h.name.clone())), false);
        self.input_set(USER, &text(x.as_ref().and_then(|h| h.user.clone())), false);
        self.input_set(
            PORT,
            &text(x.as_ref().and_then(|h| h.port).map(|p| p.to_string())),
            false,
        );
        self.hosts.error = None;
        self.hosts.page = Page::Form(Form::new(x.map(|h| h.id)));
        self.host_lookup(cx);
    }

    /// The form's fields, as they are now.
    fn host_draft(&self) -> store::Form {
        store::Form {
            name: self.input_text(NAME).to_owned(),
            destination: self.input_text(SERVER).to_owned(),
            user: self.input_text(USER).to_owned(),
            port: self.input_text(PORT).to_owned(),
        }
    }

    /// What `ssh -G` makes of the fields: no network, this computer only.
    fn host_lookup(&mut self, cx: &mut Context<Self>) {
        let draft = self.host_draft();
        let key = format!(
            "{}\n{}\n{}",
            draft.destination.trim(),
            draft.user.trim(),
            draft.port.trim()
        );
        let Page::Form(f) = &mut self.hosts.page else {
            return;
        };
        if draft.destination.trim().is_empty() {
            f.line = Default::default();
            f.resolved = None;
            return;
        }
        if f.line.0 == key {
            return;
        }
        let options = self.hosts.options();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            // A later key started its own lookup.
            let current = this.update(cx, |view, _| {
                let d = view.host_draft();
                format!("{}\n{}\n{}", d.destination.trim(), d.user.trim(), d.port.trim()) == key
            });
            if !matches!(current, Ok(true)) {
                return;
            }
            let resolved = cx
                .background_executor()
                .spawn(async move {
                    let (_, target) = draft.parse().map_err(|e| e.to_string())?;
                    ssh_config::resolve(&target, &options)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                let Page::Form(f) = &mut view.hosts.page else {
                    return;
                };
                match resolved {
                    Ok(r) => {
                        let jump = if r.jump.is_empty() {
                            String::new()
                        } else {
                            i18n::arg("hosts.through", "jump", &r.jump)
                        };
                        let words = i18n::fill(i18n::tr("hosts.resolved"), &[("user", &(r.user).to_string()), ("host", &(r.hostname).to_string()), ("port", &(r.port).to_string()), ("jump", &jump.to_string())]);
                        f.line = (key, words, false);
                        f.resolved = Some(r);
                    }
                    Err(e) => {
                        f.line = (key, e, true);
                        f.resolved = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The form changes only the name of the Host in edit.
    fn host_only_name(&self, x: &KnownHost) -> bool {
        let d = self.host_draft();
        d.destination.trim() == x.destination
            && d.user.trim() == x.user.as_deref().unwrap_or_default()
            && d.port.trim() == x.port.map(|p| p.to_string()).unwrap_or_default()
    }

    /// Saves the form. Connect then runs the check list: it finds the socket.
    /// Save is for a new name only: any other change checks again.
    fn host_form_submit(&mut self, connect: bool, cx: &mut Context<Self>) {
        let draft = self.host_draft();
        let Page::Form(f) = &mut self.hosts.page else {
            return;
        };
        if f.busy {
            return;
        }
        f.busy = true;
        f.error = None;
        let id = f.id.clone();
        let file = self.hosts.file();
        let in_use = id.as_deref().is_some_and(|id| self.host_in_use(id));
        self.bg(
            cx,
            move || {
                let saved = match &id {
                    Some(id) => store::edit(&file, id, &draft, in_use).map(|moved| (id.clone(), moved)),
                    None => store::add(&file, &draft).map(|id| (id, true)),
                };
                saved.map_err(|e| e.to_string())
            },
            move |this, saved, cx| match saved {
                Ok((id, moved)) => {
                    if moved {
                        // Another login: the next connect or check finds its socket.
                        this.host_note(&id, |m| {
                            *m = Default::default();
                        });
                    }
                    this.hosts_reload(cx);
                    if connect || moved {
                        this.host_check(id, cx);
                    } else {
                        this.hosts.page = Page::List;
                    }
                }
                Err(e) => {
                    if let Page::Form(f) = &mut this.hosts.page {
                        f.busy = false;
                        f.error = Some(e);
                    }
                }
            },
        );
    }

    /// The way back to the list, at the right of a form's or a check list's head.
    fn hosts_back(&self, cx: &Context<Self>) -> AnyElement {
        self.set_btn(
            "hosts-back",
            i18n::tr("hosts.back"),
            Btn::Std,
            Some(Self::press(cx, |this, _, _, cx| {
                this.hosts.page = Page::List;
                cx.notify();
            })),
            cx,
        )
        .into_any_element()
    }

    /// `.set-form-acts`: the buttons under a form, from the right.
    fn hosts_acts(&self, left: Vec<AnyElement>, right: Vec<AnyElement>) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .children(left)
            .child(div().flex_1())
            .children(right)
            .into_any_element()
    }

    /// Add SSH Host: the hosts of ssh config, one Connect for each. Other
    /// server… opens the fields.
    fn hosts_pick_list(&self, f: &Form, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![
            self.set_head(i18n::tr("hosts.addTitle"), vec![self.hosts_back(cx)], cx),
            self.set_cols(&[(PICK[0], i18n::tr("hosts.colName")), (PICK[1], i18n::tr("hosts.colGoesTo")), (PICK[2], "")]),
        ];
        for a in &self.hosts.aliases {
            let known = self.hosts.known.iter().any(|h| h.destination == a.name);
            let act = if known {
                self.cell_dim(i18n::tr("hosts.added"))
            } else {
                let name = a.name.clone();
                div()
                    .px(px(12.))
                    .child(self.set_btn(
                        SharedString::from(format!("hosts-alias:{}", a.name)),
                        i18n::tr("hosts.connect"),
                        Btn::Std,
                        (!f.busy).then(|| {
                            Self::press(cx, move |this, _, _, cx| {
                                this.input_set(SERVER, &name, false);
                                this.input_set(NAME, &name, false);
                                this.host_form_submit(true, cx);
                                cx.notify();
                            })
                        }),
                        cx,
                    ))
                    .into_any_element()
            };
            rows.push(
                self.set_row(
                    &PICK,
                    vec![
                        self.cell_text(a.name.clone()),
                        self.cell_mono(a.goes_to.clone()),
                        act,
                    ],
                )
                .into_any_element(),
            );
        }
        rows.push(self.hosts_acts(
            vec![
                self.set_btn(
                    "hosts-other",
                    i18n::tr("hosts.other"),
                    Btn::Std,
                    Some(Self::press(cx, |this, _, _, cx| {
                        if let Page::Form(f) = &mut this.hosts.page {
                            f.typing = true;
                        }
                        this.stops_go_to(SERVER);
                        cx.notify();
                    })),
                    cx,
                )
                .into_any_element(),
            ],
            Vec::new(),
        ));
        if let Some(e) = &f.error {
            rows.push(self.set_error(e));
        }
        rows
    }

    /// The fields: Server, what ssh makes of it, then Name, User and Port.
    fn hosts_form(&self, f: &Form, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        // SSH config holds no host: the fields are all there is to show.
        if f.id.is_none() && !f.typing && !self.hosts.aliases.is_empty() {
            return self.hosts_pick_list(f, cx);
        }
        let editing = f.id.as_deref().and_then(|id| self.hosts.find(id));
        let title = editing.map_or_else(
            || i18n::tr("hosts.addTitle").to_owned(),
            |h| i18n::arg("hosts.editTitle", "name", &h.name),
        );
        let draft = self.host_draft();
        let from_config = |v: Option<String>| v.unwrap_or_else(|| i18n::tr("hosts.fromConfig").to_owned());
        let r = f.resolved.as_ref();
        let name_hint = match store::default_name(draft.destination.trim()) {
            n if n.is_empty() => i18n::tr("hosts.namePlaceholderForm").to_owned(),
            n => n,
        };
        let field = |label: &str, key: &str, hint: &str| {
            self.set_row(
                &FIELD,
                vec![
                    self.cell_text(label.to_owned()),
                    self.set_field(key, hint, true, window, cx),
                ],
            )
            .into_any_element()
        };
        let mut rows = vec![
            self.set_head(&title, vec![self.hosts_back(cx)], cx),
            field(i18n::tr("hosts.colServer"), SERVER, i18n::tr("hosts.serverPlaceholder")),
        ];
        // What `ssh -G` makes of the fields. Nothing to say: no line.
        if !f.line.1.is_empty() {
            rows.push(if f.line.2 {
                self.set_error(&f.line.1)
            } else {
                self.set_note(&f.line.1)
            });
        }
        rows.push(field(i18n::tr("hosts.colName"), NAME, &name_hint));
        rows.push(field(
            i18n::tr("hosts.fieldUser"),
            USER,
            &from_config(r.map(|r| r.user.clone()).filter(|u| !u.is_empty())),
        ));
        rows.push(field(
            i18n::tr("hosts.fieldPort"),
            PORT,
            &from_config(r.map(|r| r.port.to_string())),
        ));
        let mut right = vec![
            self.set_btn(
                "hosts-cancel",
                i18n::tr("dialog.cancel"),
                Btn::Std,
                Some(Self::press(cx, |this, _, _, cx| {
                    this.hosts.page = Page::List;
                    cx.notify();
                })),
                cx,
            )
            .into_any_element(),
        ];
        // Only a new name needs no check.
        if editing.is_some_and(|h| self.host_only_name(h)) {
            right.push(
                self.set_btn(
                    "hosts-save",
                    i18n::tr("hosts.save"),
                    Btn::Std,
                    (!f.busy).then(|| {
                        Self::press(cx, |this, _, window, cx| {
                            this.input_blur(window, cx);
                            this.host_form_submit(false, cx);
                            cx.notify();
                        })
                    }),
                    cx,
                )
                .into_any_element(),
            );
        }
        right.push(
            self.set_btn(
                "hosts-connect",
                if f.busy { "…" } else { i18n::tr("hosts.connect") },
                Btn::Go,
                (!f.busy).then(|| {
                    Self::press(cx, |this, _, window, cx| {
                        this.input_blur(window, cx);
                        this.host_form_submit(true, cx);
                        cx.notify();
                    })
                }),
                cx,
            )
            .into_any_element(),
        );
        rows.push(self.hosts_acts(Vec::new(), right));
        if let Some(e) = &f.error {
            rows.push(self.set_error(e));
        }
        let _ = t;
        rows
    }

    // ---- The check list ----

    /// Runs the check list of one Host and shows it. The check only reads on
    /// the Host. Its outcome is noted for the list, and the socket it found
    /// is kept for this app run.
    pub fn host_check(&mut self, id: String, cx: &mut Context<Self>) {
        self.host_run_check(id, None, false, None, cx);
    }

    pub(crate) fn host_check_update(
        &mut self,
        id: String,
        reinstall: bool,
        cx: &mut Context<Self>,
    ) {
        self.host_run_check(id, Some(Fix::UpdateSkiff), reinstall, None, cx);
    }

    fn host_run_check(
        &mut self,
        id: String,
        after: Option<Fix>,
        reinstall: bool,
        result: Option<RowResult>,
        cx: &mut Context<Self>,
    ) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let Some(h) = self.hosts.find(&id).cloned() else {
            self.hosts.page = Page::List;
            self.hosts.error = Some(i18n::tr("gpui.hostGone").into());
            return;
        };
        let mut c = Check::new(id.clone());
        c.n = n;
        c.recovery.host = Some(h.clone());
        c.recovery.result = result;
        c.recovery.reinstall = reinstall;
        self.hosts.page = Page::Check(c);
        cx.notify();
        let input = repair::input(&h, &self.hosts.memo(&id));
        let options = self.hosts.options();
        let task = self
            .rt
            .spawn(async move { Ok::<_, String>(repair::report(input?, &options).await) });
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |this, cx| {
                let Page::Check(c) = &mut this.hosts.page else {
                    return;
                };
                if c.n != n {
                    return;
                }
                cx.notify();
                let report = match result {
                    Err(e) => {
                        c.error = Some(e);
                        return;
                    }
                    Ok(r) => r,
                };
                let offer = repair::offered(&h, &report, Fix::UpdateSkiff, false);

                c.report = Some(report.clone());
                if this.hosts.find(&id) != Some(&h) {
                    return;
                }
                this.host_note(&id, |m| {
                    m.ok = Some(report.ok);
                    m.update = offer;
                    if report.platform.is_some() {
                        m.skiff = report.installed;
                    }
                    if report.socket.is_some() {
                        m.socket = report.socket;
                    }
                });
                if let Some(f) = after {
                    this.host_fix(n, f, cx);
                }
            });
        })
        .detach();
    }

    /// A Host's check list: one row for each thing a connection needs.
    fn hosts_check(&self, c: &Check, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let x = self.hosts.find(&c.id);
        let name = x.map_or_else(|| i18n::tr("hosts.thisHost").to_owned(), |h| h.name.clone());
        let mut rows = vec![self.set_head(
            &fill(tr("hosts.checkTitle"), &[("name", &name)]),
            vec![self.hosts_back(cx)],
            cx,
        )];
        // Before an answer: the rows in order, the first one at work.
        let lines: Vec<(Row, Option<State>, String, Option<Fix>)> = match &c.report {
            Some(r) => r
                .rows
                .iter()
                .map(|l| (l.row, Some(l.state), l.text.clone(), l.fix))
                .collect(),
            None => Row::ALL
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let words = tr(if i == 0 {
                        "hosts.checking"
                    } else {
                        "hosts.waiting"
                    });
                    (*r, None, words.to_owned(), None)
                })
                .collect(),
        };
        for (row, mut state, mut text, mut fix) in lines {
            let title = tr(match row {
                Row::Reach => "hosts.row.reach",
                Row::HostKey => "hosts.row.hostKey",
                Row::Login => "hosts.row.login",
                Row::Supported => "hosts.row.supported",
                Row::Skiff => "hosts.row.skiff",
                Row::Sessions => "hosts.row.sessions",
                Row::Forwarding => "hosts.row.socket",
                Row::Identity => "hosts.row.identity",
                Row::Projects => "hosts.row.projects",
                Row::KeepRunning => "hosts.row.linger",
            });
            let res = c.recovery.result.as_ref().filter(|_| row == Row::Skiff);
            if let Some(r) = res {
                text = r.text.clone();
                state = Some(if r.retry.is_some() {
                    State::Failed
                } else {
                    State::Passed
                });
                fix = r.retry;
            }
            let n = c.n;
            let fix = fix.filter(|f| {
                x.zip(c.report.as_ref()).is_some_and(|(h, r)| {
                    x == c.recovery.host.as_ref() && repair::offered(h, r, *f, c.recovery.reinstall)
                })
            });
            let mark = div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(match state {
                    Some(State::Passed) => svg()
                        .path(icons::path("indicators-check"))
                        .size(px(14.))
                        .flex_none()
                        .text_color(rgb(t.ok))
                        .into_any_element(),
                    Some(State::Skipped) | None => div()
                        .size(px(8.))
                        .flex_none()
                        .border_1()
                        .border_color(rgb(t.text_dim))
                        .into_any_element(),
                    other => div()
                        .size(px(8.))
                        .flex_none()
                        .bg(rgb(match other {
                            Some(State::Failed) => t.error,
                            Some(State::Warning) => t.waiting,
                            _ => t.text_3,
                        }))
                        .into_any_element(),
                })
                .into_any_element();
            let words = div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(12.))
                .text_color(rgb(match state {
                    Some(State::Failed) => t.error_text,
                    Some(State::Passed) => t.text_2,
                    Some(State::Warning) => t.waiting_text,
                    _ => t.text_3,
                }))
                .child(div().min_w_0().flex_1().child(text))
                .when_some(fix, |d, f| {
                    d.child(self.set_btn(
                        SharedString::from(format!("host-fix:{row:?}")),
                        if res.is_some() {
                            tr("hosts.tryAgain")
                        } else {
                            recovery::label(f)
                        },
                        Btn::Go,
                        c.recovery.busy.is_none().then(|| {
                            Self::press(cx, move |this, _, _, cx| this.host_fix(n, f, cx))
                        }),
                        cx,
                    ))
                })
                .when_some(res.filter(|r| !r.output.is_empty()), |d, r| {
                    let output = r.output.clone();
                    d.child(self.set_btn(
                        "host-copy",
                        tr("hosts.copyOutput"),
                        Btn::Go,
                        Some(Self::press(cx, move |_, _, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(output.clone()))
                        })),
                        cx,
                    ))
                })
                .into_any_element();
            rows.push(
                self.set_row(
                    &CHECK,
                    vec![
                        mark,
                        div()
                            .px(px(12.))
                            .truncate()
                            .text_color(rgb(match state {
                                Some(State::Failed) => t.error_text,
                                Some(State::Warning) => t.waiting_text,
                                Some(State::Passed) => t.text,
                                _ => t.text_3,
                            }))
                            .child(title)
                            .into_any_element(),
                        words,
                    ],
                )
                .h_auto()
                .min_h(px(40.))
                .into_any_element(),
            );
        }
        if let Some(e) = &c.error {
            rows.push(self.set_error(e));
        }
        if c.recovery.busy == Some(Fix::StartSkiff) {
            rows.push(self.set_note(&fill(tr("hosts.starting"), &[("name", &name)])));
        }
        let running = c.recovery.busy.is_some() || c.report.is_none() && c.error.is_none();
        let id = c.id.clone();
        let again = self
            .set_btn(
                "hosts-again",
                if running {
                    i18n::tr("hosts.checking")
                } else {
                    i18n::tr("hosts.checkAgain")
                },
                Btn::Std,
                (!running).then(|| {
                    Self::press(cx, move |this, _, _, cx| {
                        this.host_check(id.clone(), cx);
                        cx.notify();
                    })
                }),
                cx,
            )
            .into_any_element();
        let mut right = Vec::new();
        // Connect only for a Host with no connection.
        let ok = c.report.as_ref().is_some_and(|r| r.ok);
        if ok
            && !running
            && x.is_some()
            && x == c.recovery.host.as_ref()
            && !self.hosts.up(Some(&c.id))
            && self
                .hosts
                .attempt_to(Some(&c.id))
                .is_none_or(|a| a.received.is_none() && a.phase == crate::hosts::Phase::Failed)
        {
            let id = c.id.clone();
            right.push(
                self.set_btn(
                    "hosts-connect-to",
                    &fill(tr("hosts.connectTo"), &[("name", &name)]),
                    Btn::Go,
                    Some(Self::press(cx, move |this, _, _, cx| {
                        if let Some(a) = this.hosts.attempt_to(Some(&id)) {
                            if a.received.is_none() {
                                this.host_retry(a.n, cx);
                            }
                        } else {
                            this.host_pick(Some(id.clone()), cx);
                        }
                        cx.notify();
                    })),
                    cx,
                )
                .into_any_element(),
            );
        }
        right.push(
            self.set_btn(
                "hosts-done",
                tr("hosts.done"),
                Btn::Std,
                Some(Self::press(cx, |this, _, _, cx| {
                    this.hosts.page = Page::List;
                    cx.notify();
                })),
                cx,
            )
            .into_any_element(),
        );
        rows.push(self.hosts_acts(vec![again], right));
        rows
    }

    /// The page is a Host's, and the shown remote Host does not offer it.
    /// Each Host page reads and writes through the Host's own connection,
    /// so none shows this computer's settings in the Host's place. Only
    /// Schedules needs one capability for all of its page: without it the
    /// page is one line, and no key or press of it acts. A Host that is
    /// down keeps the schedules it last sent.
    pub(super) fn tab_away(&self, tab: super::Tab) -> bool {
        if !self.remote() || tab != super::Tab::Schedules {
            return false;
        }
        match &self.connection.data {
            Some(c) => c
                .hello()
                .require(&skiff_host_api::Capability::schedules())
                .is_err(),
            None => !self.hosts.down,
        }
    }

    /// What such a page shows: its head and one line, as the desktop app says it.
    pub(super) fn page_away(&self, tab: super::Tab, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![
            self.set_head(tab.name(), Vec::new(), cx),
            self.set_note(&Self::host_refusal("hostCaps.schedules")),
        ]
    }

    /// The window moved to another Host: each page of the open Settings reads again.
    pub fn settings_reread(&mut self, cx: &mut Context<Self>) {
        let Some(now) = self.settings.as_ref().map(|s| s.tab) else {
            return;
        };
        self.host_pages_read();
        // What the pages kept is the last Host's: none of it shows or is
        // edited under the new Host's name.
        if let Some(s) = &mut self.settings {
            s.error = None;
            s.agents = Default::default();
            s.usage = Default::default();
            s.skippers = Default::default();
            s.tasks = Default::default();
            s.sessions = Default::default();
            s.disk = Default::default();
            s.files = Default::default();
        }
        for tab in super::HOST_TABS {
            self.inputs_clear(tab.prefix());
            self.open_tab(tab, tab == now, cx);
        }
    }

    /// The page: the list, the form, or a check list.
    pub fn page_hosts(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        match &self.hosts.page {
            Page::List => self.hosts_list(cx),
            Page::Form(f) => self.hosts_form(f, window, cx),
            Page::Check(c) => self.hosts_check(c, cx),
        }
    }
}

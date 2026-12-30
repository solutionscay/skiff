//! The parts every Settings page is made of, as `styles/settings.css`,
//! `styles/controls.css` and `styles/buttons.css` draw them: the page head,
//! column heads, 40px rows of cells, bands, notes, buttons, switches,
//! pickers and fields. A page lists its columns once, so heads and rows
//! stand on one grid.
use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui::{
    AnyElement, AppContext, Bounds, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window,
    base::{Button, Switch, SwitchThumb, SwitchTrack},
    div, phi,
    prelude::FluentBuilder,
    px, rgb, svg,
};
use skiff_client::host::HostConnection;

use super::stops::{Kind, Run};
use crate::{
    Workspace, icons,
    inputs::Look,
    tree::rgba_of,
    ui::{Act, CtxMenu, Entry, Item},
};

/// A column of a Settings table: a fixed width in px, or a share of the room that is left.
#[derive(Clone, Copy, PartialEq)]
pub enum Col {
    W(f32),
    Grow,
}

/// The look of a button.
#[derive(Clone, Copy, PartialEq)]
pub enum Btn {
    /// A word on a faint fill.
    Std,
    /// The one main button of a page: solid, in the text color.
    Go,
    /// Red words.
    Danger,
    /// A danger button in a table row: quiet, and red under the pointer.
    RowDanger,
}

impl Workspace {
    /// Return the waiter so the owner can cancel it or detach it.
    /// Window replies have no implicit Host switch or redraw.
    pub(crate) fn window_task<T: 'static>(
        cx: &mut Context<Self>,
        task: impl Future<Output = T> + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) -> gpui::Task<()> {
        cx.spawn(async move |this, cx| {
            let value = task.await;
            let _ = this.update(cx, |view, cx| done(view, value, cx));
        })
    }

    /// Run blocking work for the originating Host. Always invalidate the
    /// window on completion, even if that Host has since disconnected.
    pub fn bg<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let route = self.hosts.generation;
        let task = cx.background_spawn(async move { work() });
        Self::window_task(cx, task, move |view, value, cx| {
            view.with_host(route, |view| {
                if !view.hosts.down {
                    done(view, value, cx);
                }
            });
            cx.notify();
        })
        .detach();
    }

    /// Runs a daemon call off the window's thread, then `done` with its result.
    pub fn bg_client<T, F>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce(Arc<skiff_client::Client>) -> F + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = T> + Send,
    {
        let (client, rt) = (self.connection.client.clone(), self.rt.clone());
        self.bg(cx, move || rt.block_on(work(client)), done);
    }

    /// The data connection of the remote Host this window shows. None: this
    /// computer shows, the Host is down, or the connection is another Host's.
    pub(crate) fn host_data_ref(&self) -> Option<&Arc<HostConnection>> {
        let endpoint = self.hosts.find(self.hosts.shown.as_deref()?)?;
        let id = self.connection.identity.as_ref()?;
        let c = self.connection.data.as_ref()?;
        (!self.hosts.down
            && endpoint.host_id.as_deref() == Some(id.as_str())
            && &c.hello().host.host_id == id
            && !c.is_closed())
        .then_some(c)
    }

    pub fn host_data(&self) -> Option<Arc<HostConnection>> {
        self.host_data_ref().cloned()
    }

    /// That connection, when the Host offers `cap`.
    pub fn host_can(
        &self,
        cap: skiff_host_api::Capability,
    ) -> Option<Arc<HostConnection>> {
        self.host_data()
            .filter(|c| c.hello().require(&cap).is_ok())
    }

    /// A connected remote Host shows, and it does not offer `cap`. A Host
    /// that is down says nothing of what it offers.
    pub fn host_lacks(&self, cap: skiff_host_api::Capability) -> bool {
        self.remote() && !self.hosts.down && self.host_can(cap).is_none()
    }

    /// Runs a Host data call off the window's thread, then `done` with its
    /// result. `done` does not run when the window left that connection.
    pub fn bg_host<T, F>(
        &self,
        cx: &mut Context<Self>,
        c: Arc<HostConnection>,
        work: impl FnOnce(Arc<HostConnection>) -> F + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = T> + Send,
    {
        let rt = self.rt.clone();
        let job = c.clone();
        self.bg(
            cx,
            move || rt.block_on(work(job)),
            move |this, value, cx| {
                if this.remote() && this.connection.same_data(&Some(c)) {
                    done(this, value, cx);
                }
            },
        );
    }

    /// "This Host does not offer {what}…", as the desktop app says it.
    pub fn host_refusal(what: &'static str) -> String {
        crate::i18n::arg("hostCaps.refusal", "what", crate::i18n::tr(what))
    }

    /// A Base Button that is a stop of the page: a press, Enter or Space runs
    /// `run`. With none, the button is off limits and no stop. The ring is
    /// `inset` px inside the button, with a `radius` px corner. The button
    /// has the window's focus while it has the keys.
    pub fn stop_btn(
        &self,
        id: impl Into<SharedString>,
        run: Option<Run>,
        (inset, radius): (f32, f32),
        cx: &Context<Self>,
    ) -> Button {
        let id: SharedString = id.into();
        let button = Button::new(id.clone()).relative().line_height(phi());
        let Some(run) = run else {
            return button.focusable(false).disabled(true);
        };
        let (mark, handle) = self.stop_made(&id, Kind::Press, inset, radius, cx);
        let view = cx.entity();
        button
            .when_some(handle, |b, h| b.track_focus(&h))
            .cursor_pointer()
            .child(mark)
            .on_click(move |e, window, cx| {
                view.update(cx, |this, _| this.stop_take(&id));
                run(e, window, cx);
            })
    }

    /// A list that scrolls inside a page. `frame` has the list's place in
    /// the page; `list` fills it and scrolls, under the Kit's scrollbar.
    pub fn set_scroller(&self, name: &str, frame: Div, list: Stateful<Div>) -> Div {
        let handle = self
            .settings
            .as_ref()
            .map(|s| s.stops.list(name))
            .unwrap_or_default();
        frame
            .relative()
            .flex()
            .flex_col()
            .child(
                list.flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&handle),
            )
            .child(self.overlay_scrollbar(&handle))
    }

    /// The Esc keycap at the right of a page head: closes Settings.
    fn set_esc(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let run = Self::press(cx, |this, _, window, cx| {
            this.close_settings(window, cx);
            cx.notify();
        });
        let (mark, handle) = self.stop_made("set-x", Kind::Quiet, 0., 4., cx);
        let view = cx.entity();
        Button::new("set-x")
            .when_some(handle, |b, h| b.track_focus(&h))
            .accessibility_label(crate::i18n::tr("settings.close"))
            .relative()
            .ml(px(4.))
            .px(px(6.))
            .py(px(2.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .font_family("JetBrains Mono")
            .text_size(px(11.))
            .line_height(phi())
            .text_color(rgb(t.text_2))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(t.text_3)).text_color(rgb(t.text)))
            .child(mark)
            .child("Esc")
            .on_click(move |e, window, cx| {
                view.update(cx, |this, _| this.stop_take("set-x"));
                run(e, window, cx)
            })
            .into_any_element()
    }

    /// `.set-head`: the page's title, what the page adds at the right, then Esc.
    pub fn set_head(&self, title: &str, acts: Vec<AnyElement>, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .bg(rgb(t.bg))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .flex_none()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.to_owned()),
            )
            .child(div().flex_1())
            .children(acts)
            .child(self.set_esc(cx))
            .into_any_element()
    }

    /// One cell of a row or of the column heads.
    fn set_cell(&self, col: Col, first: bool, content: AnyElement) -> Div {
        let t = self.tokens;
        div()
            .h_full()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .map(|d| match col {
                Col::W(w) => d.w(px(w)).flex_none(),
                Col::Grow => d.flex_1(),
            })
            .when(!first, |d| d.border_l_1().border_color(rgb(t.rule)))
            .child(content)
    }

    /// `.set-cols`: the words over a table's columns.
    pub fn set_cols(&self, cols: &[(Col, &str)]) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_3))
            .children(cols.iter().enumerate().map(|(i, (col, words))| {
                self.set_cell(
                    *col,
                    i == 0,
                    div()
                        .px(px(12.))
                        .truncate()
                        .child((*words).to_owned())
                        .into_any_element(),
                )
            }))
            .into_any_element()
    }

    /// `.set-row`: a 40px row. One cell for each column, in order.
    pub fn set_row(&self, cols: &[Col], cells: Vec<AnyElement>) -> Div {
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
                    .zip(cols.iter())
                    .enumerate()
                    .map(|(i, (cell, col))| self.set_cell(*col, i == 0, cell)),
            )
    }

    /// `.set-band`: a 40px section head, with a count and buttons at its right.
    pub fn set_band(&self, title: &str, count: &str, acts: Vec<AnyElement>) -> AnyElement {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .bg(rgb(t.head))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text_3))
                    .child(title.to_owned()),
            )
            .child(div().flex_1())
            .when(!count.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(rgb(t.text_3))
                        .child(count.to_owned()),
                )
            })
            .children(acts)
            .into_any_element()
    }

    /// `.set-note`: one quiet line, a row high.
    pub fn set_note(&self, text: &str) -> AnyElement {
        let t = self.tokens;
        div()
            .min_h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .text_color(rgb(t.text_3))
            .child(text.to_owned())
            .into_any_element()
    }

    /// `.set-error`: the one error line of a fault.
    pub fn set_error(&self, text: &str) -> AnyElement {
        let t = self.tokens;
        div()
            .min_h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .bg(rgb(crate::theme::mix(t.bg, t.error, 0.14)))
            .text_size(px(12.))
            .text_color(rgb(t.error_text))
            .child(text.to_owned())
            .into_any_element()
    }

    /// A cell of plain words, 12px in from the cell's edge.
    pub fn cell_text(&self, text: impl Into<String>) -> AnyElement {
        div()
            .px(px(12.))
            .truncate()
            .child(text.into())
            .into_any_element()
    }

    /// A cell of quiet words: 12px, in the third text color.
    pub fn cell_dim(&self, text: impl Into<String>) -> AnyElement {
        div()
            .px(px(12.))
            .truncate()
            .text_size(px(12.))
            .text_color(rgb(self.tokens.text_3))
            .child(text.into())
            .into_any_element()
    }

    /// A cell of mono words, such as a path or a command.
    pub fn cell_mono(&self, text: impl Into<String>) -> AnyElement {
        div()
            .px(px(12.))
            .truncate()
            .font_family("JetBrains Mono")
            .text_size(px(12.))
            .text_color(rgb(self.tokens.text_2))
            .child(text.into())
            .into_any_element()
    }

    /// An empty cell.
    pub fn cell_none(&self) -> AnyElement {
        div().into_any_element()
    }

    /// `.ctl-btn`: a button 28px high, and a stop of the page. `run`: its
    /// press. With none, it is off limits.
    pub fn set_btn(
        &self,
        id: impl Into<SharedString>,
        word: &str,
        kind: Btn,
        run: Option<Run>,
        cx: &Context<Self>,
    ) -> Button {
        let t = self.tokens;
        let hover = match kind {
            Btn::Go => rgb(crate::theme::mix(t.text, t.bg, 0.14)).into(),
            Btn::Danger | Btn::RowDanger => rgba_of(t.error, 0.14),
            Btn::Std => rgba_of(t.text, 0.14),
        };
        self.stop_btn(id, run, (0., 6.), cx)
            .h(px(28.))
            .flex_none()
            .px(px(12.))
            .rounded(px(6.))
            .text_size(px(13.))
            .whitespace_nowrap()
            .map(|d| match kind {
                Btn::Go => d
                    .bg(rgb(t.text))
                    .text_color(rgb(t.bg))
                    .font_weight(FontWeight::SEMIBOLD),
                Btn::Danger => d.bg(t.btn_fill()).text_color(rgb(t.error)),
                Btn::RowDanger => d.text_color(rgb(t.text_3)),
                Btn::Std => d.bg(t.btn_fill()).text_color(rgb(t.text)),
            })
            .hover(move |s| {
                let s = s.bg(hover);
                if kind == Btn::RowDanger {
                    s.text_color(rgb(t.error))
                } else {
                    s
                }
            })
            .styles(|s| s.disabled(|s| s.opacity(0.45)))
            .child(word.to_owned())
    }

    /// A square button 28px a side with one glyph, such as the − that takes
    /// a row away. `danger`: red under the pointer. `name`: what it does, for
    /// a screen reader. With no `run`, it is off limits.
    pub fn glyph_btn(
        &self,
        id: impl Into<SharedString>,
        glyph: &'static str,
        name: &'static str,
        run: Option<Run>,
        danger: bool,
        cx: &Context<Self>,
    ) -> Button {
        let t = self.tokens;
        self.stop_btn(id, run, (0., 6.), cx)
            .accessibility_label(name)
            .size(px(28.))
            .flex_none()
            .rounded(px(6.))
            .text_size(px(14.))
            .text_color(rgb(t.text_3))
            .hover(move |s| {
                if danger {
                    s.bg(rgba_of(t.error, 0.14)).text_color(rgb(t.error))
                } else {
                    s.bg(t.btn_fill()).text_color(rgb(t.text))
                }
            })
            .styles(|s| s.disabled(|s| s.opacity(0.4)))
            .child(glyph)
    }

    /// A quiet button as high as its row: words with no fill, and one faint
    /// rounded fill, 28px high and 2px in from the sides, under the pointer.
    /// `danger`: red under the pointer. With no `run`, it is off limits.
    pub fn quiet_btn(
        &self,
        id: impl Into<SharedString>,
        label: AnyElement,
        run: Option<Run>,
        danger: bool,
        cx: &Context<Self>,
    ) -> Button {
        let t = self.tokens;
        let id: SharedString = id.into();
        let enabled = run.is_some();
        let group = SharedString::from(format!("{id}:hover"));
        self.stop_btn(id, run, (0., 6.), cx)
            .group(group.clone())
            .h_full()
            .flex_none()
            .px(px(2.))
            .styles(|s| s.disabled(|s| s.opacity(0.45)))
            .child(
                div()
                    .h(px(28.))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(12.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .whitespace_nowrap()
                    .when(enabled, |d| {
                        d.group_hover(group, move |s| {
                            if danger {
                                s.bg(rgba_of(t.error, 0.14)).text_color(rgb(t.error))
                            } else {
                                s.bg(t.btn_fill()).text_color(rgb(t.text))
                            }
                        })
                    })
                    .child(label),
            )
    }

    /// `.ctl-switch`: a switch that fills its cell. `toggle` takes the new
    /// value; with none, the switch is off limits.
    pub fn set_switch(
        &self,
        id: impl Into<SharedString>,
        on: bool,
        toggle: Option<Box<dyn Fn(&mut Self, bool, &mut Context<Self>)>>,
        cx: &Context<Self>,
    ) -> Switch {
        let t = self.tokens;
        let id: SharedString = id.into();
        let enabled = toggle.is_some();
        let view = cx.entity();
        let toggle = toggle.map(Rc::from);
        let toggle: Option<Rc<dyn Fn(&mut Self, bool, &mut Context<Self>)>> = toggle;
        // The switch is a stop of the page: the Kit turns it on Enter and Space.
        let (mark, handle) = match enabled {
            true => {
                let (mark, handle) = self.stop_made(&id, Kind::Press, 0., 6., cx);
                (Some(mark), handle)
            }
            false => (None, None),
        };
        let own = id.clone();
        Switch::new(id.clone())
            .checked(on)
            .disabled(!enabled)
            .when_some(handle, |d, h| d.track_focus(&h))
            .size_full()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .children(mark)
            .when(enabled, |d| {
                d.cursor_pointer().hover(|s| s.bg(t.btn_fill()))
            })
            .when_some(toggle, |d, toggle| {
                d.on_change(move |next, _, _, cx| {
                    view.update(cx, |this, cx| {
                        this.stop_take(&own);
                        toggle(this, next, cx);
                        cx.notify();
                    })
                })
            })
            .child(
                SwitchTrack::new(SharedString::from(format!("{id}:track")))
                    .checked(on)
                    .w(px(28.))
                    .h(px(14.))
                    .flex_none()
                    .relative()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .bg(rgb(t.bg_deep))
                    .styles(|s| {
                        s.checked(|s| s.border_color(rgb(t.text)).bg(rgba_of(t.text, 0.25)))
                    })
                    .child(
                        SwitchThumb::new(on)
                            .absolute()
                            .top(px(2.))
                            .left(px(2.))
                            .size(px(8.))
                            .rounded(px(4.))
                            .bg(rgb(t.text_dim))
                            .styles(|s| s.checked(|s| s.left(px(16.)).bg(rgb(t.text)))),
                    ),
            )
    }

    /// `.ctl-pick`: a picker that fills its cell. A press opens the list of
    /// `options` (value, label) under it; a pick goes to the page as `key`
    /// and the value. `label`: the picker's name, and the title of its list.
    /// `quiet`: the shown words are dim, as for a default.
    #[allow(clippy::too_many_arguments)]
    pub fn set_picker(
        &self,
        key: &str,
        label: &str,
        shown: &str,
        quiet: bool,
        options: Vec<(String, String)>,
        current: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let enabled = !options.is_empty();
        let (own, title, now) = (key.to_owned(), label.to_owned(), current.to_owned());
        let place = Rc::new(Cell::new(Bounds::default()));
        let at = place.clone();
        let run = enabled.then(|| {
            Self::press(cx, move |this, _, _, cx| {
                let entries = options
                    .iter()
                    .map(|(value, label)| {
                        Entry::Item(Item {
                            icon: (*value == now).then_some("indicators-check"),
                            glyph: false,
                            flip: false,
                            label: label.clone(),
                            hint: String::new(),
                            key: None,
                            danger: false,
                            disabled: false,
                            act: Act::Pick(own.clone(), value.clone()),
                        })
                    })
                    .collect::<Vec<_>>();
                let lit = options.iter().position(|o| o.0 == now).unwrap_or(0);
                this.ctx = Some(CtxMenu {
                    title: title.clone(),
                    entries,
                    // The list opens under the picker, from its left edge.
                    at: at.get().bottom_left(),
                    lit,
                    pc: this.project_color(None),
                    ..Default::default()
                });
                cx.notify();
            })
        });
        self.pick_trigger(format!("pick:{key}"), label, shown, quiet, run, place, cx)
    }

    /// The trigger of a picker: a Base Button that fills its cell, with the
    /// shown value and the mark of a list. `place` gets where the trigger
    /// is, for the list that `run` opens. With no `run`, it is off limits.
    #[allow(clippy::too_many_arguments)]
    pub fn pick_trigger(
        &self,
        id: impl Into<SharedString>,
        label: &str,
        shown: &str,
        quiet: bool,
        run: Option<Run>,
        place: Rc<Cell<Bounds<gpui::Pixels>>>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let id: SharedString = id.into();
        let enabled = run.is_some();
        let group = SharedString::from(format!("{id}:hover"));
        self.stop_btn(id, run, (4., 6.), cx)
            .role(gpui::Role::ComboBox)
            .accessibility_label(label.to_owned())
            .group(group.clone())
            .size_full()
            .p(px(4.))
            .child(
                gpui::canvas(move |at, _, _| place.set(at), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .pl(px(12.))
                    .pr(px(11.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .when(quiet, |d| d.text_color(rgb(t.text_3)))
                    .when(!enabled, |d| d.text_color(rgb(t.text_dim)))
                    .when(enabled, |d| d.group_hover(group, |s| s.bg(t.btn_fill())))
                    .child(div().min_w_0().truncate().child(shown.to_owned()))
                    .when(enabled, |d| {
                        d.child(
                            svg()
                                .path(icons::path("pick"))
                                .w(px(10.))
                                .h(px(5.))
                                .flex_none()
                                .text_color(rgb(t.text_3)),
                        )
                    }),
            )
            .into_any_element()
    }

    /// `.ctl-field`: a text field that fills its cell, on the soft field fill.
    /// Its text is `inputs[key]`: the page sets it with `input_set` and gets
    /// it back in its commit.
    pub fn set_field(
        &self,
        key: &str,
        hint: &str,
        mono: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let look = Look {
            mono,
            size: 13.,
            medium: false,
        };
        let focused = self.input_focused(key);
        div()
            .size_full()
            .p(px(4.))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .rounded(px(6.))
                    .relative()
                    .bg(rgba_of(t.text, 0.06))
                    .child(self.stop(key, Kind::Field, 0., 6., cx))
                    .when(focused, |d| {
                        d.border_1().border_color(rgb(t.text_3)).px(px(11.))
                    })
                    .child(self.input_el(key, look, t.text, hint, window, cx)),
            )
            .into_any_element()
    }

    /// A field with no fill, for a name that reads as words until it has the keys.
    pub fn set_name_field(&self, key: &str, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let look = Look {
            mono: false,
            size: 13.,
            medium: true,
        };
        let focused = self.input_focused(key);
        div()
            .size_full()
            .p(px(4.))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .rounded(px(6.))
                    .relative()
                    .child(self.stop(key, Kind::Field, 0., 6., cx))
                    .when(focused, |d| {
                        d.bg(rgba_of(t.text, 0.06))
                            .border_1()
                            .border_color(rgb(t.text_3))
                            .px(px(11.))
                    })
                    .child(self.input_el(key, look, t.text, "", window, cx)),
            )
            .into_any_element()
    }
}

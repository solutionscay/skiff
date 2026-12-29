//! The parts every Settings page is made of, as `styles/settings.css`,
//! `styles/controls.css` and `styles/buttons.css` draw them: the page head,
//! column heads, 40px rows of cells, bands, notes, buttons, switches,
//! pickers and fields. A page lists its columns once, so heads and rows
//! stand on one grid.
use gpui::{
    base::{Button, Switch, SwitchThumb, SwitchTrack},
    AnyElement, AppContext, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgb, svg,
};

use crate::{
    Workspace,
    inputs::Look,
    icons,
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
}

impl Workspace {
    /// Runs `work` off the window's thread, then `done` with its result.
    pub fn bg<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let value = task.await;
            let _ = this.update(cx, |view, cx| {
                done(view, value, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs a daemon call off the window's thread, then `done` with its result.
    pub fn bg_client<T, F>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce(std::sync::Arc<skiff_client::Client>) -> F + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = T> + Send,
    {
        let (client, rt) = (self.connection.client.clone(), self.rt.clone());
        self.bg(cx, move || rt.block_on(work(client)), done);
    }

    /// The Esc keycap at the right of a page head: closes Settings.
    fn set_esc(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        div()
            .id("set-x")
            .ml(px(4.))
            .px(px(6.))
            .py(px(2.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .font_family("JetBrains Mono")
            .text_size(px(11.))
            .text_color(rgb(t.text_2))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(t.text_3)).text_color(rgb(t.text)))
            .child("Esc")
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_settings(window, cx);
                cx.notify();
            }))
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

    /// `.ctl-btn`: a button 28px high. The caller adds `on_click`.
    pub fn set_btn(&self, id: impl Into<SharedString>, word: &str, kind: Btn) -> Button {
        let t = self.tokens;
        let hover = match kind {
            Btn::Go => rgb(crate::theme::mix(t.text, t.bg, 0.14)).into(),
            Btn::Danger => rgba_of(t.error, 0.14),
            Btn::Std => rgba_of(t.text, 0.14),
        };
        // A press leaves the keys where they are, and Tab goes from field to field.
        Button::new(id.into())
            .focusable(false)
            .h(px(28.))
            .flex_none()
            .px(px(12.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(13.))
            .whitespace_nowrap()
            .map(|d| match kind {
                Btn::Go => d
                    .bg(rgb(t.text))
                    .text_color(rgb(t.bg))
                    .font_weight(FontWeight::SEMIBOLD),
                Btn::Danger => d.bg(t.btn_fill()).text_color(rgb(t.error)),
                Btn::Std => d.bg(t.btn_fill()).text_color(rgb(t.text)),
            })
            .hover(move |s| s.bg(hover))
            .child(word.to_owned())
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
        Switch::new(id.clone())
            .checked(on)
            .disabled(!enabled)
            .tab_stop(false)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .when(enabled, |d| {
                d.cursor_pointer().hover(|s| s.bg(t.btn_fill()))
            })
            .when_some(toggle, |d, toggle| {
                d.on_change(move |next, _, _, cx| {
                    view.update(cx, |this, cx| {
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
    /// `options` (value, label); a pick goes to the page as `key` and the value.
    /// `quiet`: the shown words are dim, as for a default.
    pub fn set_picker(
        &self,
        key: &str,
        shown: &str,
        quiet: bool,
        options: Vec<(String, String)>,
        current: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let enabled = !options.is_empty();
        let (own, title, now) = (key.to_owned(), shown.to_owned(), current.to_owned());
        div()
            .id(SharedString::from(format!("pick:{key}")))
            .size_full()
            .p(px(4.))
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
                    .when(quiet || !enabled, |d| d.text_color(rgb(t.text_3)))
                    .when(enabled, |d| d.hover(|s| s.bg(t.btn_fill())))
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
            .when(enabled, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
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
                            at: e.position(),
                            lit,
                            pc: this.project_color(None),
                            ..Default::default()
                        });
                        cx.notify();
                    }))
            })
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
                    .bg(rgba_of(t.text, 0.06))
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

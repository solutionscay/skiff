//! Find in the terminal, as `terminal/terminalSearch.ts` does it: a flush bar
//! at the top right of the terminal area, for the focused pane. Each typed
//! character and Enter find the next match, Shift+Enter the one before, and
//! Escape closes the bar and gives the keys back to the pane. The search
//! itself is [`crate::screen::Screen::search`].
use crate::i18n;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement,
    Styled, Window, base::Button, div, px, rgb,
};

use crate::{Keys, Workspace, inputs::Look};

/// The key of the bar's field.
pub const FIELD: &str = "find-bar";

/// The open find bar: the session it searches.
pub struct Find {
    session: String,
}

/// What a button of the bar does.
#[derive(Clone, Copy)]
enum Step {
    Previous,
    Next,
    Close,
}

impl Workspace {
    /// Find…: the bar opens for the focused pane, with an empty field.
    pub fn open_find(&mut self) {
        let Some(id) = self.active.clone().filter(|a| self.shown_ids().contains(a)) else {
            return;
        };
        self.find_marks_off();
        self.find = Some(Find { session: id });
        self.input_open(FIELD, "");
    }

    fn find_screen(&self) -> Option<usize> {
        let id = &self.find.as_ref()?.session;
        self.screens.iter().position(|s| s.info.id == *id)
    }

    /// The highlights go. The selected match stays selected.
    fn find_marks_off(&mut self) {
        if let Some(i) = self.find_screen() {
            self.screens[i].found.clear();
        }
    }

    /// The next match of the field's text, or the one before.
    pub fn find_step(&mut self, back: bool) {
        let text = self.input_text(FIELD).to_owned();
        if let Some(i) = self.find_screen() {
            self.screens[i].search(&text, back);
        }
    }

    /// The bar closes, and its pane has the keys.
    pub fn close_find(&mut self) {
        self.find_marks_off();
        let Some(find) = self.find.take() else { return };
        self.input_drop(FIELD);
        if self.input_focus.as_deref() == Some(FIELD) {
            self.input_focus = None;
        }
        if self.shown_ids().contains(&find.session) {
            self.select(&find.session);
            self.keys = Keys::Terminal;
        }
    }

    /// A key while the bar's field has the keys. False: the key is the field's.
    pub fn find_key(&mut self, key: &str, m: Modifiers, shortcut: bool) -> bool {
        if self.input_focus.as_deref() != Some(FIELD) {
            return false;
        }
        match key {
            "enter" => self.find_step(m.shift),
            "escape" => self.close_find(),
            // The Find key again: a new, empty bar.
            "f" if shortcut && m.shift && !m.alt => self.open_find(),
            _ => return false,
        }
        true
    }

    /// `.find-bar`: the field, then previous, next and close.
    pub fn find_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        self.find.as_ref()?;
        let t = self.tokens;
        let button = |id: &'static str, glyph: &'static str, name: &'static str, step: Step| {
            Button::new(id)
                .focusable(false)
                .accessibility_label(name)
                .flex_none()
                .w(px(40.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(rgb(t.text))
                .cursor_pointer()
                .hover(|s| s.bg(t.btn_fill()))
                .child(glyph)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    match step {
                        Step::Previous => this.find_step(true),
                        Step::Next => this.find_step(false),
                        Step::Close => this.close_find(),
                    }
                    cx.notify();
                }))
        };
        let look = Look {
            mono: true,
            size: 13.,
            medium: false,
        };
        Some(
            div()
                .id("find-bar")
                .absolute()
                .top_0()
                .right_0()
                .h(px(40.))
                .flex()
                .occlude()
                .bg(rgb(t.bg_panel))
                .border_l_1()
                .border_b_1()
                .border_color(rgb(t.rule_strong))
                .child(
                    div()
                        .w(px(240.))
                        .h_full()
                        .px(px(11.))
                        .border_1()
                        .border_color(if self.input_focused(FIELD) {
                            rgb(t.text_3).into()
                        } else {
                            gpui::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .bg(self.field_fill())
                        .child(self.input_el(
                            FIELD,
                            look,
                            t.text,
                            i18n::tr("search.find"),
                            window,
                            cx,
                        )),
                )
                .child(button(
                    "find-prev",
                    "↑",
                    i18n::tr("gpui.previousMatch"),
                    Step::Previous,
                ))
                .child(button(
                    "find-next",
                    "↓",
                    i18n::tr("gpui.nextMatch"),
                    Step::Next,
                ))
                .child(button(
                    "find-close",
                    "×",
                    i18n::tr("dialog.close"),
                    Step::Close,
                ))
                .into_any_element(),
        )
    }
}

//! The window's text fields: one registry, one field with the keys. The
//! palette's query, a row's rename and every Settings field are fields here,
//! so typing, the caret, the selection, the mouse and the clipboard work the
//! same in each.
use gpui::{
    Bounds, ClipboardItem, Context, Div, InteractiveElement, Modifiers, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Stateful, Styled, TextRun, Window,
    canvas, div, px,
};

use crate::{
    Workspace,
    field::{Field, Look, Typed},
    tree::rgba_of,
};

/// The palette's query and the name of the row in rename.
pub const PALETTE: &str = "palette";
pub const RENAME: &str = "rename";

impl Workspace {
    /// A field takes the keys.
    pub fn input_open(&mut self, key: &str, field: Field) {
        self.inputs.insert(key.to_owned(), field);
        self.input_focus = Some(key.to_owned());
    }

    /// Makes a field's text, when the field does not have the keys.
    pub fn input_set(&mut self, key: &str, text: &str, multiline: bool) {
        if self.input_focus.as_deref() == Some(key) {
            return;
        }
        let mut field = Field::new(text);
        field.multiline = multiline;
        if multiline {
            field.caret = 0;
            field.anchor = 0;
        }
        self.inputs.insert(key.to_owned(), field);
    }

    pub fn input_text(&self, key: &str) -> &str {
        self.inputs.get(key).map_or("", |f| f.text.as_str())
    }

    pub fn input_focused(&self, key: &str) -> bool {
        self.input_focus.as_deref() == Some(key)
    }

    /// The field with the keys gives them up and keeps its text.
    pub fn input_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.input_focus.clone() {
            self.input_commit(&key, false, window, cx);
        }
    }

    /// Enter, Tab or a press elsewhere: the field's text goes to its owner.
    fn input_commit(
        &mut self,
        key: &str,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input_focus = None;
        self.input_drag = None;
        match key {
            PALETTE => self.palette_key("enter", window, cx),
            RENAME => self.finish_rename(true),
            // A dialog's field keeps the keys: Enter runs the dialog.
            crate::prompt::FIELD => {
                self.input_focus = Some(key.to_owned());
                if by_key {
                    self.prompt_submit(cx);
                }
            }
            crate::prompt::HEX => {
                if by_key {
                    self.color_submit(cx);
                }
            }
            crate::workspace::NAME => {
                self.input_focus = Some(key.to_owned());
                if by_key {
                    self.submit_editing();
                }
            }
            crate::fleet::NAME => self.name_fleet_done(true, !by_key, cx),
            _ => {
                let text = self.input_text(key).to_owned();
                self.settings_commit(key, &text, by_key, cx);
            }
        }
    }

    /// Escape: the field drops what was typed.
    fn input_cancel(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input_focus = None;
        self.input_drag = None;
        match key {
            PALETTE => self.palette_key("escape", window, cx),
            RENAME => self.finish_rename(false),
            crate::prompt::FIELD => self.close_prompt(),
            crate::prompt::HEX => self.close_color(),
            crate::workspace::NAME => self.close_editing(),
            crate::fleet::NAME => self.name_fleet_done(false, false, cx),
            _ => self.settings_cancel(key, cx),
        }
    }

    /// The field's text changed: a list that follows it draws again.
    fn input_changed(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            PALETTE => {
                if let Some(p) = &mut self.palette {
                    p.active = 0;
                }
            }
            RENAME => {}
            crate::prompt::FIELD => self.prompt_typed(),
            crate::prompt::HEX => self.color_typed(),
            crate::workspace::NAME => {
                if let Some(e) = &mut self.editing {
                    e.error = None;
                }
            }
            crate::fleet::NAME => {
                if let Some((_, fault)) = &mut self.naming_fleet {
                    *fault = None;
                }
            }
            _ => self.settings_typed(key, cx),
        }
    }

    /// Typed text from the platform's input handler.
    pub fn input_typed(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.input_focus.clone() else {
            return false;
        };
        if let Some(f) = self.inputs.get_mut(&key) {
            f.insert(text);
        }
        self.input_changed(&key, cx);
        true
    }

    /// A key while a field has the keys. False: the key types a character.
    pub fn input_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(name) = self.input_focus.clone() else {
            return false;
        };
        // The palette's list takes the arrows and Enter.
        if name == PALETTE && matches!(key, "up" | "down") {
            self.palette_key(key, window, cx);
            return true;
        }
        let Some(field) = self.inputs.get_mut(&name) else {
            return false;
        };
        let multiline = field.multiline;
        match field.key(key, m) {
            Typed::Used => self.input_changed(&name, cx),
            Typed::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.input_changed(&name, cx);
            }
            Typed::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text())
                    && let Some(f) = self.inputs.get_mut(&name)
                {
                    f.insert(&text);
                }
                self.input_changed(&name, cx);
            }
            Typed::Passed => match key {
                "enter" if !multiline => self.input_commit(&name, true, window, cx),
                "escape" => self.input_cancel(&name, window, cx),
                "tab" => {
                    self.input_commit(&name, true, window, cx);
                    self.input_step(&name, m.shift);
                }
                // A key with Ctrl or Alt types nothing.
                _ => return m.control || m.alt || m.platform || key.len() > 1 && key != "space",
            },
        }
        true
    }

    /// Tab and Shift+Tab: the next or previous field on screen, by its place.
    fn input_step(&mut self, from: &str, back: bool) {
        let at = self.input_at.borrow();
        let mut order: Vec<(&String, Point<Pixels>)> =
            at.iter().map(|(k, v)| (k, v.0.origin)).collect();
        order.sort_by(|a, b| {
            (a.1.y, a.1.x)
                .partial_cmp(&(b.1.y, b.1.x))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(i) = order.iter().position(|(k, _)| k.as_str() == from) else {
            return;
        };
        let n = order.len();
        let next = order[(i + if back { n - 1 } else { 1 }) % n].0.clone();
        drop(at);
        if next != from
            && let Some(f) = self.inputs.get_mut(&next)
        {
            f.select_all();
            self.input_focus = Some(next);
        }
    }

    /// A press in a field: it takes the keys, and the caret goes to the pointer.
    fn input_press(
        &mut self,
        key: &str,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input_focus.as_deref() != Some(key) {
            self.input_blur(window, cx);
            self.input_focus = Some(key.to_owned());
        }
        let Some((bounds, look)) = self.input_at.borrow().get(key).copied() else {
            return;
        };
        let scroll = self.input_scroll(key, window);
        let Some(field) = self.inputs.get_mut(key) else {
            return;
        };
        let at = field.index_at(
            e.position.x - bounds.origin.x + px(scroll),
            e.position.y - bounds.origin.y,
            look,
            window,
        );
        match e.click_count {
            2 => field.select_word(at),
            n if n >= 3 => field.select_all(),
            _ => {
                field.caret = at;
                if !e.modifiers.shift {
                    field.anchor = at;
                }
                self.input_drag = Some(key.to_owned());
            }
        }
    }

    /// A drag from a press in a field extends the selection to the pointer.
    pub fn input_drag_to(&mut self, to: Point<Pixels>, window: &mut Window) {
        let Some(key) = self.input_drag.clone() else {
            return;
        };
        let Some((bounds, look)) = self.input_at.borrow().get(&key).copied() else {
            return;
        };
        let scroll = self.input_scroll(&key, window);
        if let Some(field) = self.inputs.get_mut(&key) {
            field.caret = field.index_at(
                to.x - bounds.origin.x + px(scroll),
                to.y - bounds.origin.y,
                look,
                window,
            );
        }
    }

    /// A press outside the field with the keys ends its edit, as a blur does.
    pub fn input_press_away(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.input_focus.clone() else {
            return;
        };
        // The palette closes from its own ground.
        if key == PALETTE {
            return;
        }
        let inside = self
            .input_at
            .borrow()
            .get(&key)
            .is_some_and(|(b, _)| b.contains(&at));
        if !inside {
            self.input_blur(window, cx);
            cx.notify();
        }
    }

    /// How far a one-line field's text is moved left, so the caret stays in view.
    fn input_scroll(&self, key: &str, window: &Window) -> f32 {
        let Some(field) = self.inputs.get(key) else {
            return 0.;
        };
        let Some((bounds, look)) = self.input_at.borrow().get(key).copied() else {
            return 0.;
        };
        if field.multiline || field.text.is_empty() || !self.input_focused(key) {
            return 0.;
        }
        let run = TextRun {
            len: field.text.len(),
            font: look.face(),
            color: gpui::Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line =
            window
                .text_system()
                .shape_line(field.text.clone().into(), px(look.size), &[run], None);
        let x = f32::from(line.x_for_index(field.caret));
        (x - f32::from(bounds.size.width) + 2.).max(0.)
    }

    /// The field `key` as an element: its text, selection and caret, clipped
    /// to its box. `hint` shows while the field is empty.
    pub fn input_el(
        &self,
        key: &str,
        look: Look,
        ink: u32,
        hint: &str,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.tokens;
        let focused = self.input_focused(key);
        let empty = Field::default();
        let field = self.inputs.get(key).unwrap_or(&empty);
        let scroll = self.input_scroll(key, window);
        let view = cx.entity();
        let (own, press) = (key.to_owned(), key.to_owned());
        let lines = field.text.matches('\n').count() + 1;
        let height = look.line_height() * if field.multiline { lines as f32 } else { 1. };
        div()
            .id(SharedString::from(format!("input:{key}")))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(height))
            .overflow_hidden()
            .cursor_text()
            .child(
                // Where the text stands, for the pointer and the caret.
                canvas(
                    move |bounds: Bounds<Pixels>, _, cx| {
                        view.update(cx, |this, _| {
                            this.input_at
                                .borrow_mut()
                                .insert(own.clone(), (bounds, look));
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(div().absolute().top_0().left(px(-scroll)).child(field.show(
                look,
                focused,
                ink,
                rgba_of(t.working, 0.35),
                t.text,
            )))
            .children((field.text.is_empty() && !hint.is_empty()).then(|| {
                div()
                    .absolute()
                    .top_0()
                    .left(px(if focused { 2. } else { 0. }))
                    .h(px(look.line_height()))
                    .line_height(px(look.line_height()))
                    .text_size(px(look.size))
                    .text_color(gpui::rgb(t.text_dim))
                    .whitespace_nowrap()
                    .child(hint.to_owned())
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.input_press(&press, e, window, cx);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
    }

    /// Forget where fields stood: a page that goes takes its fields with it.
    pub fn inputs_clear(&mut self, prefix: &str) {
        self.inputs.retain(|k, _| !k.starts_with(prefix));
        self.input_at
            .borrow_mut()
            .retain(|k, _| !k.starts_with(prefix));
        if self
            .input_focus
            .as_deref()
            .is_some_and(|k| k.starts_with(prefix))
        {
            self.input_focus = None;
        }
    }
}

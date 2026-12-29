//! The dialogs that ask for a value: a text prompt with a list of names
//! (`promptAction` of the desktop app), and the color picker (`pickColor`).
//! Each dialog is a GPUI Kit Base `Dialog`: the Kit owns the modal layer, the
//! focus trap, Enter, Escape and the press on the ground. This module gives
//! it Skiff's look and says what each dialog means.
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, CursorStyle, DispatchPhase, Entity,
    FocusHandle, FontWeight, InteractiveElement, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderOnce, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Window,
    base::slider::{SliderEvent, SliderState},
    base::{
        Button, Dialog, DialogBackdrop, DialogPopup, DialogTitle, Slider, SliderIndicator,
        SliderThumb, SliderTrack,
    },
    canvas, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder,
    px, relative, rgb, rgba, svg,
};

use crate::{Workspace, icons, inputs::Look, theme::Tokens, tree::rgba_of};

/// The prompt's field and the color picker's hex field.
pub const FIELD: &str = "prompt";
pub const HEX: &str = "prompt.hex";

/// What the prompt's text is for.
#[derive(Default)]
pub enum Ask {
    #[default]
    Nothing,
    /// A branch for a new worktree. `head`: the branch the folder has checked
    /// out. `known`: git gave the branches.
    Worktree {
        project: String,
        head: String,
        known: bool,
    },
    Initials(String),
    /// The fleet of a project, and a new name for a fleet.
    Fleet(String),
    RenameFleet(String),
}

#[derive(Default)]
pub struct Prompt {
    pub ask: Ask,
    pub title: String,
    pub body: String,
    pub placeholder: String,
    pub action: String,
    /// The field starts with this text.
    pub value: String,
    pub allow_empty: bool,
    pub max: Option<usize>,
    /// Names to pick from, under a head.
    pub options: Vec<String>,
    pub options_head: String,
    /// The words of a last row that submits an empty field.
    pub clear: Option<String>,
    /// The typed text the list shows matches of, and the lit row.
    pub query: String,
    pub lit: Option<usize>,
    /// The From branch, and the branches to pick it from.
    pub from: String,
    pub from_list: Vec<String>,
    /// The From list is open, with this row lit. `from_at`: where the From box stands.
    pub from_open: bool,
    pub from_lit: usize,
    pub from_at: Option<Bounds<Pixels>>,
    pub error: Option<String>,
    pub busy: bool,
}

impl Prompt {
    /// The names that hold the typed text: the ones that start with it first.
    fn shown(&self) -> Vec<&String> {
        let q = self.query.to_lowercase();
        let starts = |n: &&String| n.to_lowercase().starts_with(&q);
        let mut out: Vec<&String> = self.options.iter().filter(starts).collect();
        out.extend(
            self.options
                .iter()
                .filter(|n| !starts(n) && n.to_lowercase().contains(&q)),
        );
        out
    }

    /// The list's rows: the shown names, then the clear row.
    fn rows(&self) -> usize {
        self.shown().len() + usize::from(self.clear.is_some())
    }

    /// A name typed in other letter case is the listed name.
    fn listed(&self, typed: &str) -> Option<&String> {
        self.options
            .iter()
            .find(|n| n.to_lowercase() == typed.to_lowercase())
    }
}

/// The color picker: hue 0..360, saturation and value 0..1.
pub struct ColorPick {
    pub project: String,
    pub hsv: [f32; 3],
}

fn to_hsv(c: u32) -> [f32; 3] {
    let [r, g, b] = [(c >> 16) & 255, (c >> 8) & 255, c & 255].map(|v| v as f32 / 255.);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = if d == 0. {
        0.
    } else if max == r {
        ((g - b) / d).rem_euclid(6.)
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    [
        (h * 60. + 360.) % 360.,
        if max == 0. { 0. } else { d / max },
        max,
    ]
}

fn to_rgb([h, s, v]: [f32; 3]) -> u32 {
    let f = |n: f32| {
        let k = (n + h / 60.) % 6.;
        ((v - v * s * k.min(4. - k).clamp(0., 1.)) * 255.).round() as u32
    };
    f(5.) << 16 | f(3.) << 8 | f(1.)
}

fn hex_of(text: &str) -> Option<u32> {
    let digits: String = text
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(6)
        .collect();
    (digits.len() == 6)
        .then(|| u32::from_str_radix(&digits, 16).ok())
        .flatten()
}

const DEFAULT_COLOR: u32 = 0xb69cff;

/// How opaque the panes are over a background image, in percent, when the project sets none.
pub const OPACITY_DEFAULT: u8 = 85;
pub const OPACITY_MIN: u8 = 40;

/// A dialog's frame over the Kit's `Dialog`: the ground, the panel with its
/// title, the sections and the two buttons. `over` is drawn over the panel.
#[derive(IntoElement)]
struct Frame {
    view: Entity<Workspace>,
    focus: FocusHandle,
    t: Tokens,
    title: String,
    width: f32,
    content: Vec<AnyElement>,
    over: Vec<AnyElement>,
    action: String,
    busy: bool,
}

impl RenderOnce for Frame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let room = window.viewport_size();
        let run = |view: &Entity<Workspace>, submit: bool| {
            let view = view.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    if submit {
                        this.dialog_submit(cx);
                    } else {
                        this.dialog_cancel();
                    }
                    cx.notify();
                });
            }
        };
        // `.confirm-cancel` and `.confirm-act`: they split the foot evenly. A
        // press leaves the keys in the dialog's field.
        let button = |id: &'static str| {
            Button::new(id)
                .focusable(false)
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(13.))
        };
        let pressed = rgba_of(t.text, 0.14);
        let (cancel, ok) = (run(&self.view, false), run(&self.view, true));
        let ground = self.view.clone();
        Dialog::new(cx)
            // The window's focus handle: the dialog has the keys also when no
            // field of it has them, and they go back when it closes.
            .focus_handle(self.focus)
            .accessibility_label(self.title.clone())
            // The app closes the dialog: a fault keeps it open.
            .on_cancel(move |e, window, cx| {
                cancel(e, window, cx);
                false
            })
            .on_ok(move |e, window, cx| {
                ok(e, window, cx);
                false
            })
            .backdrop(
                DialogBackdrop::new()
                    .absolute()
                    .size_full()
                    .bg(t.scrim())
                    .child(
                        // What is under the dialog takes no pointer. A press here closes.
                        div()
                            .id("dialog-ground")
                            .absolute()
                            .size_full()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                ground.update(cx, |this, cx| {
                                    this.dialog_cancel();
                                    cx.notify();
                                });
                            }),
                    ),
            )
            .popup(
                DialogPopup::new()
                    .w(px(self.width))
                    .max_w(room.width - px(32.))
                    .max_h(room.height - px(64.))
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(rgb(t.bg_panel))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .shadow_lg()
                    .text_size(px(13.))
                    .text_color(rgb(t.text))
                    .font_family("Inter")
                    .child(
                        DialogTitle::new()
                            .h(px(56.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(20.))
                            .border_b_1()
                            .border_color(rgb(t.rule))
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(self.title),
                    )
                    .children(self.content)
                    .child(
                        div()
                            .h(px(56.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(20.))
                            .child(
                                button("prompt-cancel")
                                    .bg(t.btn_fill())
                                    .hover(move |s| s.bg(pressed))
                                    .text_color(rgb(t.text))
                                    .child("Cancel")
                                    .on_click(run(&self.view, false)),
                            )
                            .child(
                                button("prompt-act")
                                    .disabled(self.busy)
                                    .bg(rgb(t.text))
                                    .hover(move |s| {
                                        s.bg(rgb(crate::theme::mix(t.text, t.bg, 0.14)))
                                    })
                                    .text_color(rgb(t.bg))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .styles(|s| s.disabled(|s| s.opacity(0.45)))
                                    .child(if self.busy {
                                        "…".to_owned()
                                    } else {
                                        self.action
                                    })
                                    .on_click(run(&self.view, true)),
                            ),
                    ),
            )
            .children(self.over)
    }
}

/// The lit row of a list: a 22% project-color tint and a 2px bar on the
/// left. Any other row has the hover fill under the pointer.
fn lit_row(row: Stateful<gpui::Div>, lit: bool, pc: u32, t: Tokens) -> Stateful<gpui::Div> {
    if !lit {
        return row.hover(move |s| s.bg(t.hover()));
    }
    row.relative().bg(rgba_of(pc, 0.22)).child(
        div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(2.))
            .bg(rgb(pc)),
    )
}

/// The hue strip's Kit slider. It lives while the color picker is on screen.
struct HueState {
    slider: Entity<SliderState>,
    _events: Subscription,
}

/// `.cp-hue`: the hue strip, a Kit slider from 0 to 360.
#[derive(IntoElement)]
struct Hue {
    view: Entity<Workspace>,
    hue: f32,
    rule: u32,
}

impl RenderOnce for Hue {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let view = self.view;
        let state = window.use_keyed_state("cp-hue-state", cx, |_, cx| {
            let slider = cx.new(|_| SliderState::new().min(0.).max(359.99).step(0.01));
            let events = cx.subscribe(&slider, move |_, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = event {
                    let hue = value.end();
                    view.update(cx, |this, cx| {
                        this.color_hue(hue);
                        cx.notify();
                    });
                }
            });
            HueState {
                slider,
                _events: events,
            }
        });
        let slider = state.read(cx).slider.clone();
        // The slider stands on the color's hue, also after a typed hex.
        if (slider.read(cx).value().end() - self.hue).abs() > 0.02 {
            let hue = self.hue;
            slider.update(cx, |s, cx| s.set_value(hue, window, cx));
        }
        let part = slider.read(cx).percentage().end;
        // Six runs between the pure colors.
        let hues = [
            0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff, 0xff0000,
        ];
        Slider::new(&slider).w_full().flex_none().child(
            SliderTrack::new(&slider)
                .w_full()
                .h(px(24.))
                .border_b_1()
                .border_color(rgb(self.rule))
                .cursor(CursorStyle::ResizeLeftRight)
                .child(
                    SliderIndicator::new(&slider)
                        .relative()
                        .size_full()
                        .child(div().absolute().size_full().flex().children(
                            hues.windows(2).map(|w| {
                                div().flex_1().h_full().bg(linear_gradient(
                                    90.,
                                    linear_color_stop(rgb(w[0]), 0.),
                                    linear_color_stop(rgb(w[1]), 1.),
                                ))
                            }),
                        ))
                        .child(
                            // `.cp-bar`: a white bar with a black line around it.
                            SliderThumb::new(&slider)
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(part))
                                .ml(px(-3.))
                                .w(px(6.))
                                .border_1()
                                .border_color(rgb(0x000000))
                                .bg(rgb(0xffffff)),
                        ),
                ),
        )
    }
}

impl Workspace {
    // ---- The prompt ----

    pub fn open_prompt(&mut self, mut prompt: Prompt) {
        self.ctx = None;
        self.menu = None;
        // Opened with a list: the current name is lit and selected, so typing replaces it.
        if prompt.options.is_empty() && prompt.clear.is_none() {
            self.input_open(FIELD, &prompt.value);
        } else {
            prompt.lit = prompt.options.iter().position(|n| *n == prompt.value);
            self.input_open_selected(FIELD, &prompt.value);
        }
        self.prompt = Some(prompt);
    }

    pub fn close_prompt(&mut self) {
        self.prompt = None;
        self.inputs_clear(FIELD);
        if self.input_focused(FIELD) {
            self.input_focus = None;
        }
    }

    /// The field's text changed.
    pub fn prompt_typed(&mut self) {
        let Some(p) = &mut self.prompt else { return };
        let max = p.max;
        let text = self.input_text(FIELD).to_owned();
        if let Some(max) = max
            && text.chars().count() > max
        {
            let cut: String = text.chars().take(max).collect();
            self.input_put(FIELD, &cut);
        }
        let query = self.input_text(FIELD).trim().to_owned();
        if let Some(p) = &mut self.prompt {
            p.query = query;
            // A typed name that the list shows is lit.
            let q = p.query.to_lowercase();
            p.lit = p.shown().iter().position(|n| n.to_lowercase() == q);
            p.error = None;
            p.from_open = false;
        }
    }

    /// Up and Down: the lit row's name goes in the field, selected. The
    /// clear row empties the field.
    fn prompt_step(&mut self, back: bool) {
        let Some(p) = &mut self.prompt else { return };
        let n = p.rows();
        if n == 0 {
            return;
        }
        let next = match p.lit {
            None if back => n - 1,
            None => 0,
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
        };
        let name = p.shown().get(next).map(|n| (*n).clone()).unwrap_or_default();
        p.lit = Some(next);
        self.input_open_selected(FIELD, &name);
    }

    /// The typed name is a branch the list shows: git checks it out, with no From.
    fn prompt_free(&self) -> bool {
        self.prompt
            .as_ref()
            .is_some_and(|p| p.listed(self.input_text(FIELD).trim()).is_some())
    }

    /// Enter or the dialog's button.
    pub fn prompt_submit(&mut self, cx: &mut Context<Self>) {
        let typed = self.input_text(FIELD).trim().to_owned();
        let Some(p) = &mut self.prompt else { return };
        if p.busy {
            return;
        }
        let value = p.listed(&typed).cloned().unwrap_or(typed);
        if value.is_empty() && !p.allow_empty {
            p.error = Some(format!("Type {}.", p.placeholder));
            return;
        }
        match &p.ask {
            Ask::Nothing => self.close_prompt(),
            Ask::Worktree { project, head, .. } => {
                let checkout = p.listed(&value).is_some();
                let base = (!checkout && p.from != *head).then(|| p.from.clone());
                let project = project.clone();
                p.busy = true;
                p.error = None;
                self.add_worktree(project, value, base, checkout, cx);
            }
            Ask::Fleet(project) => {
                let project = project.clone();
                self.close_prompt();
                self.join_fleet(project, value.trim().to_owned(), cx);
            }
            Ask::RenameFleet(old) => {
                let old = old.clone();
                if value.trim() == old {
                    return self.close_prompt();
                }
                p.busy = true;
                p.error = None;
                self.rename_fleet(old, value, cx);
            }
            Ask::Initials(project) => {
                let project = project.clone();
                self.close_prompt();
                self.project_edit(cx, move || {
                    skiff_core::config::set_project_short(&project, &value)
                });
            }
        }
    }

    /// Escape, Cancel or a press on the ground. An open From list closes
    /// first. A dialog that waits for its action stays.
    pub(crate) fn dialog_cancel(&mut self) {
        if let Some(p) = &mut self.prompt {
            if p.from_open {
                p.from_open = false;
                return;
            }
            if p.busy {
                return;
            }
        }
        self.close_prompt();
        self.close_color();
        self.opacity = None;
        self.close_editing();
    }

    /// Enter or the action button of the dialog on screen.
    pub(crate) fn dialog_submit(&mut self, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.submit_editing();
        } else if self.opacity.is_some() {
            self.opacity_submit(cx);
        } else if self.color.is_some() {
            self.color_submit(cx);
        } else if self.prompt.as_ref().is_some_and(|p| p.from_open) {
            self.from_pick(None);
        } else {
            self.prompt_submit(cx);
        }
    }

    /// A key while a dialog of this file is open. False: the key types a
    /// character. The Kit's dialog takes Enter and Escape before the window
    /// has them; they are here for a key that comes by the window.
    pub fn prompt_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match key {
            "enter" => {
                self.dialog_submit(cx);
                return true;
            }
            "escape" => {
                self.dialog_cancel();
                return true;
            }
            _ => {}
        }
        if self.editing.is_some() {
            if !self.input_focused(crate::workspace::NAME) {
                self.input_focus = Some(crate::workspace::NAME.to_owned());
            }
            return match key {
                "tab" => true,
                _ => self.input_key(key, m, window, cx),
            };
        }
        if let Some((_, percent)) = &mut self.opacity {
            match key {
                "left" | "down" => *percent = percent.saturating_sub(1).max(OPACITY_MIN),
                "right" | "up" => *percent = (*percent + 1).min(100),
                _ => {}
            }
            return true;
        }
        if self.color.is_some() {
            if self.input_focused(HEX) {
                return self.input_key(key, m, window, cx);
            }
            return true;
        }
        // The open From list has the keys.
        if let Some(p) = self.prompt.as_mut().filter(|p| p.from_open) {
            let n = p.from_list.len().max(1);
            match key {
                "up" => p.from_lit = (p.from_lit + n - 1) % n,
                "down" => p.from_lit = (p.from_lit + 1) % n,
                "home" => p.from_lit = 0,
                "end" => p.from_lit = n - 1,
                _ => {}
            }
            return true;
        }
        match key {
            "up" | "down" => self.prompt_step(key == "up"),
            "tab" => {}
            _ => {
                if !self.input_focused(FIELD) {
                    self.input_focus = Some(FIELD.to_owned());
                }
                return self.input_key(key, m, window, cx);
            }
        }
        true
    }

    /// The From box opens or closes its list, with the From branch lit.
    fn from_toggle(&mut self) {
        let Some(p) = &mut self.prompt else { return };
        p.from_open = !p.from_open && !p.from_list.is_empty() && !p.busy;
        p.from_lit = p.from_list.iter().position(|n| *n == p.from).unwrap_or(0);
    }

    /// A branch of the From list is the From branch: the row `at`, else the lit one.
    fn from_pick(&mut self, at: Option<usize>) {
        let Some(p) = &mut self.prompt else { return };
        if let Some(name) = p.from_list.get(at.unwrap_or(p.from_lit)) {
            p.from = name.clone();
        }
        p.from_open = false;
    }

    /// The branches the new branch can start from, as a list under the From
    /// box. It is drawn in the dialog's own layer, over the panel.
    fn from_list_view(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let Some(p) = self.prompt.as_ref().filter(|p| p.from_open) else {
            return Vec::new();
        };
        let Some(at) = p.from_at else {
            return Vec::new();
        };
        let pc = self.project_color(None);
        let mut list = div()
            .id("prompt-from-list")
            .occlude()
            .absolute()
            .left(at.origin.x)
            .top(at.origin.y + at.size.height + px(4.))
            .w(at.size.width)
            .max_h(px(248.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(px(4.))
            .rounded(px(8.))
            .bg(rgb(t.bg_raised))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .shadow_lg()
            .font_family("JetBrains Mono")
            .text_size(px(13.))
            .text_color(rgb(t.text));
        for (i, name) in p.from_list.iter().enumerate() {
            let lit = p.from_lit == i;
            list = list.child(
                div()
                    .id(("prompt-from-row", i))
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .cursor_pointer()
                    .map(|d| lit_row(d, lit, pc, t))
                    .child(
                        svg()
                            .path(icons::path("indicators-check"))
                            .size(px(14.))
                            .flex_none()
                            .text_color(rgb(t.text_2))
                            .when(*name != p.from, |s| s.invisible()),
                    )
                    .child(div().min_w_0().truncate().child(if name.is_empty() {
                        "HEAD".to_owned()
                    } else {
                        name.clone()
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.from_pick(Some(i));
                        cx.notify();
                    })),
            );
        }
        vec![
            // A press away from the list closes it.
            div()
                .id("prompt-from-ground")
                .absolute()
                .size_full()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(p) = &mut this.prompt {
                            p.from_open = false;
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
            list.into_any_element(),
        ]
    }

    /// A dialog 480px wide: the sections stand edge to edge between the title and the buttons.
    pub(crate) fn dialog(
        &self,
        title: String,
        content: Vec<AnyElement>,
        action: String,
        busy: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.dialog_of(title, 480., content, Vec::new(), action, busy, cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dialog_of(
        &self,
        title: String,
        width: f32,
        content: Vec<AnyElement>,
        over: Vec<AnyElement>,
        action: String,
        busy: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        Frame {
            view: cx.entity(),
            focus: self.focus.clone(),
            t: self.tokens,
            title,
            width,
            content,
            over,
            action,
            busy,
        }
        .into_any_element()
    }

    /// `--field`: the soft fill of a field.
    pub(crate) fn field_fill(&self) -> gpui::Hsla {
        rgba_of(self.tokens.text, 0.06)
    }

    /// `.confirm-body`: the line under a dialog's title.
    pub(crate) fn dialog_body(&self, words: &str) -> AnyElement {
        let t = self.tokens;
        div()
            .flex_none()
            .px(px(20.))
            .py(px(16.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(13.))
            .line_height(px(21.))
            .text_color(rgb(t.text_2))
            .child(words.to_owned())
            .into_any_element()
    }

    /// `.prompt-error`: the one error line of a dialog.
    pub(crate) fn dialog_error(&self, words: &str) -> gpui::Div {
        let t = self.tokens;
        div()
            .flex_none()
            .px(px(20.))
            .py(px(10.))
            .bg(rgb(crate::theme::mix(t.bg_panel, t.error, 0.14)))
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(rgb(t.error_text))
            .child(words.to_owned())
    }

    pub fn prompt_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        if self.color.is_some() {
            return self.color_view(window, cx);
        }
        if self.opacity.is_some() {
            return self.opacity_view(cx);
        }
        if self.editing.is_some() {
            return self.editing_view(window, cx);
        }
        let t = self.tokens;
        let p = self.prompt.as_ref()?;
        let pc = self.project_color(None);
        let look = Look {
            mono: true,
            size: 13.,
            medium: false,
        };
        let mut content: Vec<AnyElement> = Vec::new();
        if !p.body.is_empty() {
            content.push(self.dialog_body(&p.body));
        }
        // `.prompt-input`
        content.push(
            div()
                .id("prompt-field")
                .h(px(32.))
                .flex_none()
                .mx(px(20.))
                .mt(px(16.))
                .mb(px(4.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .bg(self.field_fill())
                .child(self.input_el(FIELD, look, t.text, &p.placeholder, window, cx))
                .into_any_element(),
        );
        // What stands under the field, when it is not the buttons, starts at a rule.
        let mut ruled = false;
        let shown = p.shown();
        if p.rows() > 0 {
            let row = |i: usize| {
                let lit = p.lit == Some(i);
                div()
                    .id(("prompt-row", i))
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(20.))
                    .cursor_pointer()
                    .map(|d| lit_row(d, lit, pc, t))
            };
            let mut list = div()
                .id("prompt-list")
                .max_h(px(200.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .font_family("JetBrains Mono");
            for (i, name) in shown.iter().enumerate() {
                let pick = (*name).clone();
                list = list.child(
                    row(i)
                        .child(div().min_w_0().truncate().child((*name).clone()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.input_put(FIELD, &pick);
                            this.prompt_submit(cx);
                            cx.notify();
                        })),
                );
            }
            let named = !shown.is_empty();
            content.push(
                div()
                    .flex_none()
                    .mt(px(12.))
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .children((named && !p.options_head.is_empty()).then(|| {
                        div()
                            .h(px(20.))
                            .flex_none()
                            .flex()
                            .items_end()
                            .px(px(20.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_dim))
                            .child(p.options_head.to_uppercase())
                    }))
                    .child(list)
                    // The clear row stays pinned under the names, behind a rule.
                    .children(p.clear.clone().map(|words| {
                        row(shown.len())
                            .when(named, |d| d.border_t_1().border_color(rgb(t.rule)))
                            .text_color(rgb(t.text_2))
                            .child(words)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.input_put(FIELD, "");
                                this.prompt_submit(cx);
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
            );
            ruled = true;
        }
        // `.prompt-from`: the From branch shows for a new branch, when git gave the branches.
        if let Ask::Worktree { known: true, .. } = p.ask
            && !self.prompt_free()
        {
            let from = if p.from.is_empty() {
                "HEAD".to_owned()
            } else {
                p.from.clone()
            };
            // Where the box stands, for its list.
            let view = cx.entity();
            let mark = canvas(
                move |bounds: Bounds<Pixels>, _, cx| {
                    view.update(cx, |this, _| {
                        if let Some(p) = &mut this.prompt {
                            p.from_at = Some(bounds);
                        }
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full();
            content.push(
                div()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(20.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_2))
                            .child("From:"),
                    )
                    .child(
                        Button::new("prompt-from")
                            .focusable(false)
                            .accessibility_label("The branch the new branch starts from")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pl(px(12.))
                            .pr(px(11.))
                            .rounded(px(6.))
                            .bg(self.field_fill())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.btn_fill()))
                            .child(mark)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(13.))
                                    .child(from),
                            )
                            .child(
                                svg()
                                    .path(icons::path("pick"))
                                    .w(px(10.))
                                    .h(px(5.))
                                    .flex_none()
                                    .text_color(rgb(t.text_3)),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.from_toggle();
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            ruled = true;
        }
        if let Some(e) = &p.error {
            content.push(
                self.dialog_error(e)
                    .when(!ruled, |d| {
                        d.mt(px(12.)).border_t_1().border_color(rgb(t.rule))
                    })
                    .into_any_element(),
            );
        }
        Some(self.dialog_of(
            p.title.clone(),
            480.,
            content,
            self.from_list_view(cx),
            p.action.clone(),
            p.busy,
            cx,
        ))
    }

    // ---- The background opacity ----

    /// `pickBackgroundOpacity`: how opaque the project's terminals are over
    /// its image. The panes show each value as the slider moves.
    pub fn open_opacity(&mut self, project: &str) {
        let Some(p) = self.projects.iter().find(|p| p.name == project) else {
            return;
        };
        if self.live() || p.background.is_none() {
            return;
        }
        self.ctx = None;
        self.menu = None;
        self.opacity = Some((
            project.to_owned(),
            p.background_opacity.unwrap_or(OPACITY_DEFAULT),
        ));
    }

    fn opacity_submit(&mut self, cx: &mut Context<Self>) {
        let Some((project, percent)) = self.opacity.take() else {
            return;
        };
        // Hold the value until the project list comes back with it.
        if let Some(p) = self.projects.iter_mut().find(|p| p.name == project) {
            p.background_opacity = Some(percent);
        }
        self.project_edit(cx, move || {
            skiff_core::config::set_project_background_opacity(&project, Some(percent))
        });
    }

    fn opacity_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let (project, percent) = self.opacity.as_ref()?;
        // `.opacity-row`: the slider and its value on one row.
        let row = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(16.))
            .px(px(20.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(self.slider_el(crate::slider::Which::Opacity, true, cx)),
            )
            .child(
                div()
                    .w(px(40.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .font_family("JetBrains Mono")
                    .text_size(px(12.))
                    .text_color(rgb(t.text_2))
                    .child(format!("{percent}%")),
            );
        let body = self.dialog_body(
            "How opaque this project's terminals are over its image. Lower shows more of the image.",
        );
        Some(self.dialog(
            format!("Background opacity: {project}"),
            vec![body, row.into_any_element()],
            "Set opacity".into(),
            false,
            cx,
        ))
    }

    // ---- The color picker ----

    /// `pickProjectColor`: the picker for a project's accent.
    pub fn open_color(&mut self, project: &str) {
        if self.live() {
            return;
        }
        let Some(p) = self.projects.iter().find(|p| p.name == project) else {
            return;
        };
        let start = p.color.as_deref().and_then(hex_of).unwrap_or(DEFAULT_COLOR);
        self.ctx = None;
        self.menu = None;
        self.input_put(HEX, &format!("#{start:06x}"));
        self.color = Some(ColorPick {
            project: project.to_owned(),
            hsv: to_hsv(start),
        });
    }

    pub fn close_color(&mut self) {
        if self.color.take().is_some() {
            self.inputs_clear(HEX);
            if self.input_focused(HEX) {
                self.input_focus = None;
            }
            self.color_drag = 0;
        }
    }

    /// The hex field's text changed: six digits set the color.
    pub fn color_typed(&mut self) {
        let typed = hex_of(self.input_text(HEX));
        if let (Some(c), Some(v)) = (&mut self.color, typed) {
            c.hsv = to_hsv(v);
        }
    }

    /// The picker's color goes to the hex field. The field gives up the keys.
    fn color_show(&mut self) {
        let Some(c) = &self.color else { return };
        let hex = format!("#{:06x}", to_rgb(c.hsv));
        if self.input_focused(HEX) {
            self.input_focus = None;
        }
        self.input_put(HEX, &hex);
    }

    /// The hue strip moved.
    fn color_hue(&mut self, hue: f32) {
        let Some(c) = &mut self.color else { return };
        // The strip also reports the hue the app gave it.
        if (c.hsv[0] - hue).abs() < 0.05 {
            return;
        }
        c.hsv[0] = hue;
        self.color_show();
    }

    /// The pointer on the saturation and value area, while it drags there.
    pub fn color_drag_to(&mut self, at: gpui::Point<Pixels>) {
        if self.color_drag != 1 {
            return;
        }
        let (Some(c), Some(b)) = (&mut self.color, self.color_at[0]) else {
            return;
        };
        let x = (f32::from(at.x - b.origin.x) / f32::from(b.size.width).max(1.)).clamp(0., 1.);
        let y = (f32::from(at.y - b.origin.y) / f32::from(b.size.height).max(1.)).clamp(0., 1.);
        c.hsv = [c.hsv[0], x, 1. - y];
        self.color_show();
    }

    pub fn color_submit(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &self.color else { return };
        let (project, hex) = (c.project.clone(), format!("#{:06x}", to_rgb(c.hsv)));
        self.close_color();
        self.project_edit(cx, move || {
            skiff_core::config::set_project_color(&project, &hex)
        });
    }

    fn color_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.tokens;
        let c = self.color.as_ref()?;
        let [h, s, v] = c.hsv;
        let now = to_rgb(c.hsv);
        let pure = to_rgb([h, 1., 1.]);
        // The area knows where it stands, and follows the pointer of a drag
        // that began on it, also outside its box.
        let view = cx.entity();
        let track = canvas(
            {
                let view = view.clone();
                move |bounds: Bounds<Pixels>, _, cx| {
                    view.update(cx, |this, _| this.color_at[0] = Some(bounds));
                }
            },
            move |_, _, window, _| {
                let moved = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && e.dragging() {
                        moved.update(cx, |this, cx| {
                            if this.color_drag == 1 {
                                this.color_drag_to(e.position);
                                cx.notify();
                            }
                        });
                    }
                });
                let up = view.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        up.update(cx, |this, _| this.color_drag = 0);
                    }
                });
            },
        )
        .absolute()
        .size_full();
        // `.cp-area`: saturation across, value down.
        let area = div()
            .id("cp-area")
            .relative()
            .h(px(200.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(t.rule))
            .cursor_crosshair()
            .bg(rgb(pure))
            .child(track)
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgba(0xffffffff), 0.),
                linear_color_stop(rgba(0xffffff00), 1.),
            )))
            .child(div().absolute().size_full().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x00000000), 0.),
                linear_color_stop(rgba(0x000000ff), 1.),
            )))
            .child(
                // `.cp-dot`: a white ring with a black line around it.
                div()
                    .absolute()
                    .left(relative(s))
                    .top(relative(1. - v))
                    .ml(px(-7.))
                    .mt(px(-7.))
                    .size(px(14.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(0x000000))
                    .child(
                        div()
                            .size_full()
                            .rounded(px(6.))
                            .border_2()
                            .border_color(rgb(0xffffff)),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.color_drag = 1;
                    this.color_drag_to(e.position);
                    cx.notify();
                }),
            );
        let hue = Hue {
            view: cx.entity(),
            hue: h,
            rule: t.rule,
        };
        // `.cp-readout`: the color's chip and its hex code.
        let readout = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(t.rule))
            .bg(rgb(t.bg_deep))
            .child(
                div()
                    .w(px(40.))
                    .h_full()
                    .flex_none()
                    .border_r_1()
                    .border_color(rgb(t.rule))
                    .bg(rgb(now)),
            )
            .child(
                div()
                    .id("cp-code")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .px(px(20.))
                    .child(self.input_el(
                        HEX,
                        Look {
                            mono: true,
                            size: 13.,
                            medium: false,
                        },
                        t.text,
                        "",
                        window,
                        cx,
                    )),
            );
        let title = format!("Color for {}", c.project);
        Some(self.dialog(
            title,
            vec![
                area.into_any_element(),
                hue.into_any_element(),
                readout.into_any_element(),
            ],
            "Set color".into(),
            false,
            cx,
        ))
    }
}

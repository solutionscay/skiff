//! The dialogs that ask for a value: a text prompt with a list of names
//! (`promptAction` of the desktop app), and the color picker (`pickColor`).
use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement, IntoElement, Modifiers,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Stateful,
    StatefulInteractiveElement, Styled, Window, canvas, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder, px, rgb, rgba, svg,
};

use crate::{
    Workspace,
    field::{Field, Look},
    icons,
    tree::rgba_of,
    ui::{Act, CtxMenu, Entry, Item},
};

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
    pub error: Option<String>,
    pub busy: bool,
}

impl Prompt {
    /// The names that hold the typed text.
    fn shown(&self) -> Vec<&String> {
        let q = self.query.to_lowercase();
        self.options
            .iter()
            .filter(|n| n.to_lowercase().contains(&q))
            .collect()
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

impl Workspace {
    // ---- The prompt ----

    pub fn open_prompt(&mut self, prompt: Prompt) {
        self.ctx = None;
        self.menu = None;
        self.input_open(FIELD, Field::new(&prompt.value));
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
        if let (Some(max), Some(f)) = (p.max, self.inputs.get_mut(FIELD))
            && f.text.chars().count() > max
        {
            *f = Field::new(&f.text.chars().take(max).collect::<String>());
        }
        p.query = self
            .inputs
            .get(FIELD)
            .map_or("", |f| f.text.trim())
            .to_owned();
        p.lit = None;
        p.error = None;
    }

    /// Up and Down: the lit row's name goes in the field.
    fn prompt_step(&mut self, back: bool) {
        let Some(p) = &mut self.prompt else { return };
        let shown = p.shown();
        if shown.is_empty() {
            return;
        }
        let n = shown.len();
        let next = match p.lit {
            None if back => n - 1,
            None => 0,
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
        };
        let name = shown[next].clone();
        p.lit = Some(next);
        self.inputs.insert(FIELD.to_owned(), Field::new(&name));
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

    /// A key while a dialog of this file is open. False: the key types a character.
    pub fn prompt_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
                "enter" => self.opacity_submit(cx),
                "escape" => self.opacity = None,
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
            match key {
                "enter" => self.color_submit(cx),
                "escape" => self.close_color(),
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

    /// The branches the new branch can start from.
    fn prompt_from_menu(&mut self, at: Point<Pixels>) {
        let Some(p) = &self.prompt else { return };
        let entries: Vec<Entry> = p
            .from_list
            .iter()
            .map(|name| {
                Entry::Item(Item {
                    icon: (*name == p.from).then_some("indicators-check"),
                    glyph: false,
                    flip: false,
                    label: if name.is_empty() {
                        "HEAD".into()
                    } else {
                        name.clone()
                    },
                    hint: String::new(),
                    key: None,
                    danger: false,
                    disabled: false,
                    act: Act::PromptFrom(name.clone()),
                })
            })
            .collect();
        let lit = p.from_list.iter().position(|n| *n == p.from).unwrap_or(0);
        self.ctx = Some(CtxMenu {
            title: "The branch the new branch starts from".into(),
            entries,
            at,
            lit,
            pc: self.project_color(None),
            filter: true,
            ..Default::default()
        });
    }

    /// A dialog's frame: the scrim, the panel with its title, the content and the two buttons.
    pub(crate) fn dialog(
        &self,
        title: String,
        content: Vec<AnyElement>,
        action: String,
        busy: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let button = |id: &'static str| {
            div()
                .id(id)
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
        div()
            .id("prompt-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.scrim())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_prompt();
                    this.close_color();
                    this.opacity = None;
                    this.close_editing();
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("prompt-panel")
                    .w(px(480.))
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(rgb(t.bg_panel))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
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
                            .child(title),
                    )
                    .child(
                        div()
                            .px(px(20.))
                            .py(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .border_b_1()
                            .border_color(rgb(t.rule))
                            .children(content),
                    )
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
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_prompt();
                                        this.close_color();
                                        this.opacity = None;
                                        this.close_editing();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                button("prompt-act")
                                    .bg(rgb(t.text))
                                    .hover(|s| s.bg(rgb(crate::theme::mix(t.text, t.bg, 0.14))))
                                    .text_color(rgb(t.bg))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(busy, |d| d.opacity(0.6))
                                    .child(action)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.editing.is_some() {
                                            this.submit_editing();
                                        } else if this.opacity.is_some() {
                                            this.opacity_submit(cx);
                                        } else if this.color.is_some() {
                                            this.color_submit(cx);
                                        } else {
                                            this.prompt_submit(cx);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn boxed(&self, id: &'static str) -> Stateful<gpui::Div> {
        let t = self.tokens;
        div()
            .id(id)
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .rounded(px(6.))
            .bg(rgb(t.bg_raised))
            .border_1()
            .border_color(rgb(t.rule_strong))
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
        let look = Look {
            mono: false,
            size: 13.,
            medium: false,
        };
        let mut content: Vec<AnyElement> = Vec::new();
        if !p.body.is_empty() {
            content.push(
                div()
                    .text_size(px(13.))
                    .line_height(px(21.))
                    .text_color(rgb(t.text_2))
                    .child(p.body.clone())
                    .into_any_element(),
            );
        }
        content.push(
            self.boxed("prompt-field")
                .child(self.input_el(FIELD, look, t.text, &p.placeholder, window, cx))
                .into_any_element(),
        );
        let shown = p.shown();
        if !p.options.is_empty() || p.clear.is_some() {
            let mut list = div()
                .id("prompt-list")
                .max_h(px(200.))
                .overflow_y_scroll()
                .flex()
                .flex_col();
            for (i, name) in shown.iter().enumerate() {
                let lit = p.lit == Some(i);
                let pick = (*name).clone();
                list = list.child(
                    div()
                        .id(("prompt-row", i))
                        .h(px(32.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(12.))
                        .cursor_pointer()
                        .font_family("JetBrains Mono")
                        .text_size(px(12.))
                        .text_color(rgb(t.text_2))
                        .when(lit, |d| d.bg(t.row_sel()).text_color(rgb(t.text)))
                        .when(!lit, |d| d.hover(|s| s.bg(t.hover())))
                        .child(div().truncate().child((*name).clone()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.inputs.insert(FIELD.to_owned(), Field::new(&pick));
                            this.prompt_submit(cx);
                            cx.notify();
                        })),
                );
            }
            content.push(
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(t.rule))
                    .children((!p.options_head.is_empty()).then(|| {
                        div()
                            .h(px(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(12.))
                            .bg(rgb(t.head))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_3))
                            .child(p.options_head.clone())
                    }))
                    .child(list)
                    // The clear row stays pinned under the names.
                    .children(p.clear.clone().map(|words| {
                        div()
                            .id("prompt-clear")
                            .h(px(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(12.))
                            .border_t_1()
                            .border_color(rgb(t.rule))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_2))
                            .hover(|s| s.bg(t.hover()))
                            .child(words)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inputs.insert(FIELD.to_owned(), Field::new(""));
                                this.prompt_submit(cx);
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
            );
        }
        // The From branch shows for a new branch, when git gave the branches.
        if let Ask::Worktree { known: true, .. } = p.ask
            && !self.prompt_free()
        {
            let from = if p.from.is_empty() {
                "HEAD".to_owned()
            } else {
                p.from.clone()
            };
            content.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(13.))
                            .text_color(rgb(t.text_2))
                            .child("From:"),
                    )
                    .child(
                        self.boxed("prompt-from")
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.))
                            .cursor_pointer()
                            .hover(|s| s.bg(t.hover()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(12.))
                                    .child(from),
                            )
                            .child(
                                svg()
                                    .path(icons::path("pick"))
                                    .size(px(14.))
                                    .flex_none()
                                    .text_color(rgb(t.text_dim)),
                            )
                            .on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                                this.prompt_from_menu(e.position());
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        if let Some(e) = &p.error {
            content.push(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(rgb(t.error_text))
                    .child(e.clone())
                    .into_any_element(),
            );
        }
        Some(self.dialog(p.title.clone(), content, p.action.clone(), p.busy, cx))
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

    /// The pointer on the opacity slider.
    pub fn opacity_drag_to(&mut self, at: Point<Pixels>) {
        let (Some((_, percent)), Some(track)) = (&mut self.opacity, self.opacity_at) else {
            return;
        };
        let part = f32::from(at.x - track.origin.x) / f32::from(track.size.width).max(1.);
        let span = f32::from(100 - OPACITY_MIN);
        *percent = OPACITY_MIN + (part.clamp(0., 1.) * span).round() as u8;
    }

    fn opacity_submit(&mut self, cx: &mut Context<Self>) {
        let Some((project, percent)) = self.opacity.take() else {
            return;
        };
        self.opacity_drag = false;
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
        let part = f32::from(percent - OPACITY_MIN) / f32::from(100 - OPACITY_MIN);
        let view = cx.entity();
        let row = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .id("opacity-slider")
                    .relative()
                    .flex_1()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(
                        canvas(
                            move |bounds: Bounds<Pixels>, _, cx| {
                                view.update(cx, |this, _| this.opacity_at = Some(bounds));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(div().w_full().h(px(3.)).bg(rgb(t.rule_strong)))
                    .child(
                        div()
                            .absolute()
                            .top(px(5.))
                            .left(gpui::relative(part))
                            .ml(px(-14. * part))
                            .size(px(14.))
                            .rounded(px(7.))
                            .border_2()
                            .border_color(rgb(t.bg_panel))
                            .bg(rgb(t.working)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.opacity_drag = true;
                            this.opacity_drag_to(e.position);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .w(px(44.))
                    .flex_none()
                    .font_family("JetBrains Mono")
                    .text_size(px(12.))
                    .text_color(rgb(t.text_2))
                    .child(format!("{percent}%")),
            );
        let body = div()
            .text_size(px(13.))
            .line_height(px(21.))
            .text_color(rgb(t.text_2))
            .child("How opaque this project's terminals are over its image. Lower shows more of the image.");
        Some(self.dialog(
            format!("Background opacity: {project}"),
            vec![body.into_any_element(), row.into_any_element()],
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
        self.inputs
            .insert(HEX.to_owned(), Field::new(&format!("#{start:06x}")));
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

    /// The pointer on the area (1) or the hue bar (2).
    pub fn color_drag_to(&mut self, at: Point<Pixels>) {
        let which = self.color_drag;
        let (Some(c), Some(b)) = (
            &mut self.color,
            self.color_at[usize::from(which.max(1)) - 1],
        ) else {
            return;
        };
        let x = (f32::from(at.x - b.origin.x) / f32::from(b.size.width).max(1.)).clamp(0., 1.);
        let y = (f32::from(at.y - b.origin.y) / f32::from(b.size.height).max(1.)).clamp(0., 1.);
        match which {
            1 => c.hsv = [c.hsv[0], x, 1. - y],
            2 => c.hsv[0] = x * 359.99,
            _ => return,
        }
        let hex = format!("#{:06x}", to_rgb(c.hsv));
        if self.input_focused(HEX) {
            self.input_focus = None;
        }
        self.inputs.insert(HEX.to_owned(), Field::new(&hex));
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
        // Where a part stands, for the pointer.
        let mark = |slot: usize| {
            let view = cx.entity();
            canvas(
                move |bounds: Bounds<Pixels>, _, cx| {
                    view.update(cx, |this, _| this.color_at[slot] = Some(bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };
        let press = |which: u8| {
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.color_drag = which;
                this.color_drag_to(e.position);
                cx.notify();
            })
        };
        let area = div()
            .id("cp-area")
            .relative()
            .h(px(160.))
            .flex_none()
            .rounded(px(6.))
            .overflow_hidden()
            .cursor_crosshair()
            .bg(rgb(pure))
            .child(mark(0))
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
                div()
                    .absolute()
                    .left(gpui::relative(s))
                    .top(gpui::relative(1. - v))
                    .ml(px(-7.))
                    .mt(px(-7.))
                    .size(px(14.))
                    .rounded(px(7.))
                    .border_2()
                    .border_color(rgb(0xffffff))
                    .bg(rgb(now)),
            )
            .on_mouse_down(MouseButton::Left, press(1));
        // The hue bar: six runs between the pure colors.
        let hues = [
            0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff, 0xff0000,
        ];
        let hue = div()
            .id("cp-hue")
            .relative()
            .h(px(14.))
            .flex_none()
            .rounded(px(7.))
            .cursor_pointer()
            .child(mark(1))
            .child(
                div()
                    .absolute()
                    .size_full()
                    .rounded(px(7.))
                    .overflow_hidden()
                    .flex()
                    .children(hues.windows(2).map(|w| {
                        div().flex_1().h_full().bg(linear_gradient(
                            90.,
                            linear_color_stop(rgb(w[0]), 0.),
                            linear_color_stop(rgb(w[1]), 1.),
                        ))
                    })),
            )
            .child(
                div()
                    .absolute()
                    .left(gpui::relative(h / 360.))
                    .top(px(-3.))
                    .ml(px(-3.))
                    .w(px(6.))
                    .h(px(20.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(0x000000))
                    .bg(rgb(0xffffff)),
            )
            .on_mouse_down(MouseButton::Left, press(2));
        let readout = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .size(px(36.))
                    .flex_none()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.rule_strong))
                    .bg(rgb(now)),
            )
            .child(
                self.boxed("cp-code")
                    .flex_1()
                    .min_w_0()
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

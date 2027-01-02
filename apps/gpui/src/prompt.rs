//! The dialogs that ask for a value: a text prompt with a list of names
//! (`promptAction` of the desktop app), and the color picker (`pickColor`).
//! Each dialog is a GPUI Kit Base `Dialog`: the Kit owns the modal layer, the
//! focus trap, Tab, Enter, Escape and the press on the ground. The field, the
//! buttons, the boxes and the slider of a dialog are the Kit's tab stops, and
//! the window's focus is on one of them while the dialog is open. This module
//! gives the dialog Skiff's look and says what each dialog means.
use crate::i18n;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{
    AnyElement, App, AppContext, Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle,
    FontWeight, InteractiveElement, IntoElement, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderOnce, ScrollHandle, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Window,
    base::slider::{SliderEvent, SliderState},
    base::{
        Button, Combobox, Dialog, DialogBackdrop, DialogPopup, DialogTitle, Scrollbar,
        ScrollbarAxis, Select, Slider, SliderIndicator, SliderThumb, SliderTrack,
        actions::{Cancel, Confirm, SelectDown, SelectUp},
    },
    canvas, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder,
    px, relative, rgb, rgba, svg,
};

use crate::{Workspace, icons, inputs::Look, theme::Tokens, tree::rgba_of};

/// The prompt's field and the color picker's hex field.
pub const FIELD: &str = "prompt";
pub const HEX: &str = "prompt.hex";

/// The stops of a dialog: the dialog itself, its two buttons, the From box
/// and the opacity slider.
pub(crate) const HOST: &str = "dialog";
pub(crate) const CANCEL: &str = "dialog.cancel";
pub(crate) const ACT: &str = "dialog.act";
/// The confirm dialog and its two buttons.
pub(crate) const CONFIRM: &str = "confirm";
pub(crate) const CONFIRM_CANCEL: &str = "confirm.cancel";
pub(crate) const CONFIRM_ACT: &str = "confirm.act";
const FROM_LIST: &str = "dialog.from.list";
const FROM: &str = "dialog.from";
const HUE: &str = "dialog.hue";
pub(crate) const OPACITY: &str = "dialog.opacity";

thread_local! {
    /// The focus handle of each stop of the dialog on screen, by name. The
    /// app names a stop to give it the keys and to ask if it has them.
    static STOPS: RefCell<HashMap<String, FocusHandle>> = RefCell::default();
    /// The scroll place of each list of the dialog on screen.
    static SCROLLS: RefCell<HashMap<&'static str, ScrollHandle>> = RefCell::default();
}

/// The focus handle of a dialog's stop.
pub(crate) fn stop(name: &str, cx: &App) -> FocusHandle {
    STOPS.with_borrow_mut(|stops| {
        stops
            .entry(name.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    })
}

/// The stop has the window's focus.
pub(crate) fn stop_has_keys(name: &str, window: &Window) -> bool {
    STOPS.with_borrow(|stops| stops.get(name).is_some_and(|h| h.is_focused(window)))
}

/// The name of the stop with the window's focus.
pub(crate) fn stop_with_keys(window: &Window) -> Option<String> {
    STOPS.with_borrow(|stops| {
        stops
            .iter()
            .find(|(_, h)| h.is_focused(window))
            .map(|(name, _)| name.clone())
    })
}

/// No dialog is on screen: its stops and lists go.
pub(crate) fn stops_forget() {
    STOPS.with_borrow_mut(HashMap::clear);
    SCROLLS.with_borrow_mut(HashMap::clear);
}

/// The scroll place of a dialog's list.
pub(crate) fn scroll(name: &'static str) -> ScrollHandle {
    SCROLLS.with_borrow_mut(|all| all.entry(name).or_insert_with(ScrollHandle::new).clone())
}

/// A list of a dialog with the Kit's scrollbar over its right edge. The Kit
/// scrolls the list to the stop that takes the keys.
pub(crate) fn scrolled(name: &'static str, list: Stateful<gpui::Div>, t: Tokens) -> gpui::Div {
    let handle = scroll(name);
    let bar = crate::controls::scrollbar(&handle, rgba_of(t.text, 0.28));
    let frame = div().relative().min_h_0().flex().flex_col();
    Scrollbar::bind_scroll_parent(frame, Rc::new(handle.clone()), ScrollbarAxis::Vertical)
        .child(list.track_scroll(&handle))
        .child(bar)
}

impl Workspace {
    pub(crate) fn dialog_top(&self) -> Pixels {
        px(self.title_h() + self.menu_bar_height())
    }
}

/// Dim the page below the window bars. The full backdrop still blocks input.
pub(crate) fn dialog_backdrop(top: Pixels, t: Tokens) -> DialogBackdrop {
    DialogBackdrop::new().absolute().size_full().child(
        div()
            .absolute()
            .top(top)
            .left_0()
            .right_0()
            .bottom_0()
            .bg(t.scrim()),
    )
}

/// `.confirm-cancel` and `.confirm-act`: a button of a dialog's foot. The two
/// split the foot evenly. The one with the keys shows a 1px line after
/// keyboard use.
pub(crate) fn foot_button(
    id: &'static str,
    name: &str,
    label: impl Into<gpui::SharedString>,
    t: Tokens,
    cx: &App,
) -> Button {
    let label = label.into();
    Button::new(id)
        .accessibility_label(label.clone())
        .child(label)
        .track_focus(&stop(name, cx))
        .flex_1()
        .min_w_0()
        .h(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(rgb(t.text_3)))
        .cursor_pointer()
        .text_size(px(13.))
}

/// What the prompt's text is for.
#[derive(Default)]
pub enum Ask {
    #[default]
    Nothing,
    HostFolder(Box<crate::side::folders::Picker>),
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
    /// A new name for a known Host, by its id.
    Host(String),
    HostSecret(u64, skiff_client::host::check::Fix),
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
    pub suggestions_hidden: bool,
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
    pub title: String,
    /// The project that takes the color. `None`: the avatar of Avatar….
    pub project: Option<String>,
    pub hsv: [f32; 3],
    /// The color was not saved.
    pub error: Option<String>,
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
    extra: Option<AnyElement>,
    unavailable: bool,
    danger: bool,
    view: Entity<Workspace>,
    focus: FocusHandle,
    t: Tokens,
    title: String,
    width: f32,
    content: Vec<AnyElement>,
    over: Vec<AnyElement>,
    action: String,
    busy: bool,
    /// The stop that takes the keys when the dialog opens with no field.
    first: &'static str,
    /// A field of the dialog has the keys.
    field: bool,
}

impl RenderOnce for Frame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let room = window.viewport_size();
        let workspace = self.view.read(cx);
        let top = workspace.dialog_top();
        let project_color = cfg!(target_os = "linux")
            && workspace.color.as_ref().is_some_and(|c| c.project.is_some());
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
        // The dialog opened with no field, or the stop with the keys went:
        // the keys go to the dialog's first stop.
        if !self.field && !self.focus.contains_focused(window, cx) {
            window.focus(&stop(self.first, cx), cx);
        }
        let pressed = rgba_of(t.text, 0.14);
        let cancel = run(&self.view, false);
        let cancel_label = i18n::tr("dialog.cancel");
        let action = if self.busy { "…".to_owned() } else { self.action };
        let enter = self.view.clone();
        let ground = self.view.clone();
        let esc = self.view.clone();
        Dialog::new(cx)
            .pt(top)
            // The dialog's own focus handle: the Kit keeps Tab among the
            // stops under it.
            .focus_handle(self.focus)
            .accessibility_label(self.title.clone())
            // The app closes the dialog: a fault keeps it open.
            .on_cancel(move |e, window, cx| {
                // Esc in the workspace search with text clears it first.
                let cleared = esc.update(cx, |this, cx| {
                    let clear = this.editing.is_some()
                        && this.input_focused(crate::workspace::SEARCH)
                        && !this.input_text(crate::workspace::SEARCH).is_empty();
                    if clear {
                        this.editing_search_clear();
                        cx.notify();
                    }
                    clear
                });
                if !cleared {
                    cancel(e, window, cx);
                }
                false
            })
            // Enter, from a stop that is no field.
            .on_ok(move |_, window, cx| {
                enter.update(cx, |this, cx| {
                    this.dialog_enter(window, cx);
                    cx.notify();
                });
                false
            })
            .backdrop(
                dialog_backdrop(top, t)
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
                    // Classic rounds half pixels toward the larger y coordinate.
                    // Bias vertical centering by half a device pixel to match it.
                    .when(project_color, |popup| {
                        popup.mt(px(1. / window.scale_factor()))
                    })
                    .w(px(self.width))
                    .max_w(room.width - px(32.))
                    .max_h(room.height - top - px(64.))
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
                            .children(self.extra)
                            .child(
                                foot_button("prompt-cancel", CANCEL, cancel_label, t, cx)
                                    .bg(t.btn_fill())
                                    .hover(move |s| s.bg(pressed))
                                    .text_color(rgb(t.text))
                                    .on_click(run(&self.view, false)),
                            )
                            .child(
                                foot_button("prompt-act", ACT, action, t, cx)
                                    .disabled(self.busy || self.unavailable)
                                    .bg(rgb(if self.danger { t.danger } else { t.text }))
                                    .hover(move |s| {
                                        let base = if self.danger { t.danger } else { t.text };
                                        s.bg(rgb(crate::theme::mix(base, t.bg, 0.14)))
                                    })
                                    .text_color(rgb(if self.danger { t.danger_text } else { t.bg }))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .styles(|s| s.disabled(|s| s.opacity(0.45)))
                                    .on_click(run(&self.view, true)),
                            ),
                    ),
            )
            .children(self.over)
    }
}

/// Base leaves the options to the application. Direct activation also works
/// when a screen reader picks an option outside the scroll viewport.
fn option(
    row: Stateful<gpui::Div>,
    label: String,
    selected: bool,
    active: bool,
    pick: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> Stateful<gpui::Div> {
    let activate = Rc::new(cx.processor(move |this, (), window, cx| {
        pick(this, window, cx);
        cx.notify();
    }));
    let click = activate.clone();
    row.role(gpui::Role::ListBoxOption)
        .aria_label(label)
        .aria_selected(selected)
        .when(active, |d| d.aria_active_descendant())
        .on_click(move |_, window, cx| click((), window, cx))
        .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, cx| {
            activate((), window, cx);
        })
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
    focus_color: u32,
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
        if slider.read(cx).value().end() != self.hue {
            let hue = self.hue;
            slider.update(cx, |s, cx| s.set_value(hue, window, cx));
        }
        let part = slider.read(cx).percentage().end;
        // Six runs between the pure colors.
        let hues = [
            0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff, 0xff0000,
        ];
        let focus = stop(HUE, cx).tab_stop(true);
        let range = Slider::new(&slider)
            .accessibility_label(i18n::local("Hue", "Matiz", "色相"))
            .track_focus(&focus)
            .w_full()
            .child(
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
            );
        let ring = focus.is_focused(window) && window.last_input_was_keyboard();
        div()
            .relative()
            .w_full()
            .flex_none()
            .capture_any_mouse_down(move |e, window, cx| {
                if e.button == MouseButton::Left {
                    window.focus(&focus, cx);
                }
            })
            .child(range)
            .when(ring, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(rgb(self.focus_color)),
                )
            })
    }
}

impl Workspace {
    // ---- The prompt ----

    pub fn open_prompt(&mut self, mut prompt: Prompt) {
        self.ctx = None;
        if matches!(prompt.ask, Ask::HostSecret(..))
            || matches!(
                self.prompt.as_ref().map(|p| &p.ask),
                Some(Ask::HostSecret(..))
            )
        {
            self.input_drop(FIELD);
        }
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
            p.suggestions_hidden = false;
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
        p.suggestions_hidden = false;
        let next = match p.lit {
            None if back => n - 1,
            None => 0,
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
        };
        let named = p.shown().len();
        let name = p
            .shown()
            .get(next)
            .map(|n| (*n).clone())
            .unwrap_or_default();
        p.lit = Some(next);
        // The lit name is in sight. The clear row stays under the names.
        if next < named {
            scroll("prompt.list").scroll_to_item(next);
        }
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
        let typed = if matches!(
            self.prompt.as_ref().map(|p| &p.ask),
            Some(Ask::HostSecret(..))
        ) {
            self.host_secret(cx)
        } else {
            self.input_text(FIELD).trim().to_owned()
        };
        let Some(p) = &mut self.prompt else { return };
        if p.busy {
            return;
        }
        let value = if p.options.is_empty() {
            typed
        } else {
            p.listed(&typed).cloned().unwrap_or(typed)
        };
        if value.is_empty() && !p.allow_empty {
            p.error = Some(i18n::arg("dialog.typeField", "field", &p.placeholder));
            // The field takes the keys for the text.
            self.input_focus = Some(FIELD.to_owned());
            return;
        }
        match &p.ask {
            Ask::Nothing => self.close_prompt(),
            Ask::HostFolder(_) => self.pick_submit(cx),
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
            Ask::HostSecret(n, fix) => {
                let (n, fix) = (*n, *fix);
                self.close_prompt();
                self.submit_host_secret(n, fix, value, cx);
            }
            Ask::Host(id) => {
                let id = id.clone();
                self.host_rename(&id, &value, cx);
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
        if self.pick_cancel() {
            return;
        }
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
        self.close_task_dialog();
    }

    /// Enter or the action button of the dialog on screen.
    pub(crate) fn dialog_submit(&mut self, cx: &mut Context<Self>) {
        if self.task_dialog.is_some() {
            self.task_submit(false, cx);
        } else if self.editing.is_some() {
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

    /// Enter: Cancel with the keys cancels. Any other stop runs the action,
    /// as `actionDialog` does. In the workspace dialog only the name and Done
    /// run it, and a Remove button takes its own Enter.
    pub(crate) fn dialog_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if stop_has_keys(CANCEL, window) {
            return self.dialog_cancel();
        }
        if self.editing.is_some() {
            return self.editing_enter(window, cx);
        }
        self.dialog_submit(cx);
    }

    /// Tab and Shift+Tab from a field: the next or previous stop of the
    /// dialog, as the Kit goes from a stop that is no field. The keys stay
    /// in the dialog.
    pub(crate) fn dialog_tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let host = stop(HOST, cx);
        self.input_tabbed = true;
        let mut seen = Vec::new();
        loop {
            if back {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if host.contains_focused(window, cx) {
                break;
            }
            // No stop of the dialog can take the keys: the dialog has them.
            let now = window.focused(cx);
            if seen.contains(&now) {
                host.focus(window, cx);
                break;
            }
            seen.push(now);
        }
    }

    /// A key while a dialog of this file is open. False: the key types a
    /// character in the field with the keys. The Kit takes Tab, Enter and
    /// Escape from a button, a box or the slider before the window has them.
    /// They are here from a field, which has its own keys.
    pub fn prompt_key(
        &mut self,
        key: &str,
        m: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.task_dialog.is_some() {
            return self.task_key(key, m, window, cx);
        }
        if self.pick_key(key, m, cx) {
            return true;
        }
        let bare = !m.control && !m.alt && !m.platform;
        match key {
            "enter" => {
                self.dialog_enter(window, cx);
                return true;
            }
            "escape" => {
                self.dialog_cancel();
                return true;
            }
            "tab" if bare => {
                self.dialog_tab(m.shift, window, cx);
                return true;
            }
            _ => {}
        }
        if self.editing.is_some() {
            if bare && key == "down" && self.editing_search_down(window, cx) {
                return true;
            }
            if bare && matches!(key, "up" | "down") && self.editing_step(key == "up", window, cx) {
                return true;
            }
            return !(self.input_focused(crate::workspace::NAME)
                || self.input_focused(crate::workspace::SEARCH))
                || self.input_key(key, m, window, cx);
        }
        // Range keys stop at the focused Kit slider before this window handler.
        if stop_has_keys(OPACITY, window) || stop_has_keys(HUE, window) {
            return false;
        }
        if self.color.is_some() {
            return !self.input_focused(HEX) || self.input_key(key, m, window, cx);
        }
        if self.prompt.as_ref().is_some_and(|p| p.from_open) {
            self.from_step(key);
            return true;
        }
        // A button has the keys: no key types.
        if !self.input_focused(FIELD) {
            return true;
        }
        match key {
            "up" | "down" => self.prompt_step(key == "up"),
            _ => return self.input_key(key, m, window, cx),
        }
        true
    }

    fn from_step(&mut self, key: &str) {
        let Some(p) = self.prompt.as_mut().filter(|p| p.from_open) else {
            return;
        };
        let n = p.from_list.len().max(1);
        p.from_lit = match key {
            "up" => (p.from_lit + n - 1) % n,
            "down" => (p.from_lit + 1) % n,
            "home" => 0,
            "end" => n - 1,
            _ => return,
        };
        scroll("prompt.from").scroll_to_item(p.from_lit);
    }

    /// The list takes focus without adding a second tab stop.
    fn from_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.prompt else { return };
        p.from_open = open && !p.from_list.is_empty() && !p.busy;
        cx.notify();
        if !p.from_open {
            return;
        }
        window.focus(&stop(FROM, cx), cx);
        p.from_lit = p.from_list.iter().position(|n| *n == p.from).unwrap_or(0);
        scroll("prompt.from").scroll_to_item(p.from_lit);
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
            .role(gpui::Role::ListBox)
            .aria_label(i18n::tr("newWorktree.fromAria"))
            .track_focus(&stop(FROM_LIST, cx))
            // The overlay is a sibling of the popup. Route activation and
            // dismissal to Select, and continue Tab from its trigger.
            .key_context("Select")
            .on_action(|action: &Confirm, window, cx| {
                stop(FROM, cx).dispatch_action(action, window, cx);
            })
            .on_action(|action: &Cancel, window, cx| {
                stop(FROM, cx).dispatch_action(action, window, cx);
            })
            .on_action(|_: &crate::input::TabKey, window, cx| {
                window.focus(&stop(FROM, cx), cx);
                cx.propagate();
            })
            .on_action(|_: &crate::input::TabBackKey, window, cx| {
                window.focus(&stop(FROM, cx), cx);
                cx.propagate();
            })
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                this.from_step("up");
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| {
                this.from_step("down");
                cx.notify();
            }))
            .max_h(px(238.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for (i, name) in p.from_list.iter().enumerate() {
            let lit = p.from_lit == i;
            let label = if name.is_empty() {
                "HEAD"
            } else {
                name.as_str()
            };
            list = list.child(
                option(
                    div().id(("prompt-from-row", i)),
                    label.to_owned(),
                    *name == p.from,
                    lit,
                    move |this, window, cx| {
                        window.focus(&stop(FROM, cx), cx);
                        this.from_pick(Some(i));
                    },
                    cx,
                )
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
                .child(div().min_w_0().truncate().child(label.to_owned())),
            );
        }
        // Keep focus in the list during a pointer press.
        let panel = scrolled("prompt.from", list, t)
            .id("prompt-from-panel")
            .occlude()
            .absolute()
            .left(at.origin.x)
            .top(at.origin.y + at.size.height + px(4.))
            .w(at.size.width)
            .py(px(4.))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(rgb(t.bg_raised))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .shadow_lg()
            .font_family("JetBrains Mono")
            .text_size(px(13.))
            .text_color(rgb(t.text))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        vec![
            // A press away from the list closes it.
            div()
                .id("prompt-from-ground")
                .absolute()
                .size_full()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.from_open(false, window, cx);
                        window.focus(&stop(FROM, cx), cx);
                    }),
                )
                .into_any_element(),
            panel.into_any_element(),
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

    /// A dialog of this file or the confirm is on screen.
    pub(crate) fn dialog_open(&self) -> bool {
        self.confirm.is_some()
            || self.prompt.is_some()
            || self.color.is_some()
            || self.opacity.is_some()
            || self.editing.is_some()
            || self.task_dialog.is_some()
            || self.theme_pick.is_some()
            || self.avatar.is_some()
            // The F1 sheet, About and the palette keep their stops too.
            || self.info_sheet()
            || self.palette.is_some()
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
            extra: self.pick_new_button(cx).or_else(|| self.task_extra(cx)),
            unavailable: self.pick_unavailable() || self.task_unavailable(),
            danger: matches!(
                self.prompt.as_ref().map(|p| &p.ask),
                Some(Ask::HostSecret(
                    _,
                    skiff_client::host::check::Fix::FixPermissions
                ))
            ),
            view: cx.entity(),
            focus: stop(HOST, cx),
            t: self.tokens,
            title,
            width,
            content,
            over,
            action,
            busy,
            // The slider of the opacity dialog, else the action, as on desktop.
            first: if self.opacity.is_some() { OPACITY } else { ACT },
            field: self.input_focus.is_some(),
        }
        .into_any_element()
    }

    /// `.prompt-input`: the box of a dialog's field. It shows a 1px line
    /// while the field has the keys.
    pub(crate) fn field_box(&self, id: &'static str, key: &str) -> Stateful<gpui::Div> {
        let t = self.tokens;
        div()
            .id(id)
            .h(px(32.))
            .px(px(11.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(self.field_fill())
            .border_1()
            .border_color(if self.input_focused(key) {
                rgb(t.text_3).into()
            } else {
                gpui::transparent_black()
            })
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
            return self.opacity_view(window, cx);
        }
        if self.editing.is_some() {
            return self.editing_view(window, cx);
        }
        if self.task_dialog.is_some() {
            return self.task_view(window, cx);
        }
        let t = self.tokens;
        let Some(p) = self.prompt.as_ref() else {
            if !self.dialog_open() {
                stops_forget();
            }
            return None;
        };
        if let Ask::HostFolder(picker) = &p.ask {
            return Some(self.pick_view(picker, window, cx));
        }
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
        let shown = p.shown();
        let open = !p.suggestions_hidden && (!shown.is_empty() || p.clear.is_some());
        let field = self
            .field_box("prompt-field", FIELD)
            .flex_none()
            .mx(px(20.))
            .mt(px(16.))
            .mb(px(4.))
            .child(self.input_el(FIELD, look, t.text, &p.placeholder, window, cx));
        if p.options.is_empty() && p.clear.is_none() {
            content.push(field.into_any_element());
        } else {
            // Base transfers the combobox role and expanded state to the Kit input.
            // Keep its focus handle as the only stop, including during navigation.
            let view = cx.entity();
            let combo = Combobox::new("prompt-suggestions")
                .open(open)
                .disabled(p.busy)
                .accessibility_label(p.placeholder.clone())
                .on_open_change(cx.processor(|this, show: bool, _, cx| {
                    if let Some(p) = &mut this.prompt {
                        p.suggestions_hidden = !show;
                        cx.notify();
                    }
                }))
                .on_confirm(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.prompt_submit(cx);
                        cx.notify();
                    })
                })
                .child(field);
            content.push(
                div()
                    .flex_none()
                    // Suggestions are inline. Escape still cancels the dialog.
                    .capture_action(cx.listener(|this, _: &Cancel, _, cx| {
                        this.dialog_cancel();
                        cx.notify();
                        cx.stop_propagation();
                    }))
                    // A closed list still accepts a new name on Enter.
                    .when(!open, |d| {
                        d.capture_action(cx.listener(|this, _: &Confirm, _, cx| {
                            this.prompt_submit(cx);
                            cx.notify();
                            cx.stop_propagation();
                        }))
                    })
                    .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                        this.prompt_step(true);
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &SelectDown, _, cx| {
                        this.prompt_step(false);
                        cx.notify();
                    }))
                    .child(combo)
                    .into_any_element(),
            );
        }
        let mut ruled = false;
        if open {
            let row = |i: usize, label: String, pick: String| {
                let lit = p.lit == Some(i);
                option(
                    div().id(("prompt-row", i)),
                    label,
                    lit,
                    lit,
                    move |this, _, cx| {
                        if this.prompt.as_ref().is_some_and(|p| !p.busy) {
                            this.input_put(FIELD, &pick);
                            this.prompt_submit(cx);
                        }
                    },
                    cx,
                )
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
                list = list.child(
                    row(i, (*name).clone(), (*name).clone())
                        .child(div().min_w_0().truncate().child((*name).clone())),
                );
            }
            let named = !shown.is_empty();
            content.push(
                div()
                    .id("prompt-options")
                    .role(gpui::Role::ListBox)
                    .aria_label(if p.options_head.is_empty() {
                        p.placeholder.clone()
                    } else {
                        p.options_head.clone()
                    })
                    .flex_none()
                    .mt(px(12.))
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .min_h_0()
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
                    .child(scrolled("prompt.list", list, t))
                    // The clear row stays pinned under the names, behind a rule.
                    .children(p.clear.clone().map(|words| {
                        row(shown.len(), words.clone(), String::new())
                            .when(named, |d| d.border_t_1().border_color(rgb(t.rule)))
                            .text_color(rgb(t.text_2))
                            .child(words)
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
            let from_stop = stop(FROM, cx);
            let keys = from_stop.clone();
            let focused = (from_stop.is_focused(window) || stop_has_keys(FROM_LIST, window))
                && window.last_input_was_keyboard();
            let open = p.from_open;
            let view_confirm = cx.entity();
            let mark = canvas(
                move |bounds: Bounds<Pixels>, window, cx| {
                    let away = !keys.is_focused(window) && !stop_has_keys(FROM_LIST, window);
                    let open = view.update(cx, |this, _| {
                        this.prompt.as_mut().is_some_and(|p| {
                            p.from_at = Some(bounds);
                            p.from_open
                        })
                    });
                    // The window restores focus if a handle has no rendered node.
                    // Transfer it only after the overlay joins the dialog tree.
                    if open && keys.is_focused(window) {
                        let list = stop(FROM_LIST, cx);
                        window.defer(cx, move |window, cx| {
                            if list.is_rendered(window) && stop_has_keys(FROM, window) {
                                window.focus(&list, cx);
                            }
                        });
                    } else if open && away {
                        window.defer(cx, move |_, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(p) = &mut this.prompt {
                                    p.from_open = false;
                                }
                                cx.notify();
                            });
                        });
                    }
                },
                |_, _, _, _| {},
            )
            // The whole box, with its 1px line.
            .absolute()
            .top(px(-1.))
            .left(px(-1.))
            .right(px(-1.))
            .bottom(px(-1.));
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
                            .child(i18n::tr("newWorktree.from")),
                    )
                    .child(
                        Select::new("prompt-from")
                            .focus_handle(&from_stop)
                            .disabled(p.busy || p.from_list.is_empty())
                            .open(open)
                            .accessibility_label(i18n::tr("newWorktree.fromAria"))
                            .accessibility_value(from.clone())
                            .on_open_change(cx.processor(Self::from_open))
                            .on_confirm(move |window, cx| {
                                view_confirm.update(cx, |this, cx| {
                                    window.focus(&stop(FROM, cx), cx);
                                    this.from_pick(None);
                                    cx.notify();
                                })
                            })
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id("prompt-from-trigger")
                                    .relative()
                                    .w_full()
                                    .min_w_0()
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_start()
                                    .gap(px(8.))
                                    .pl(px(11.))
                                    .pr(px(10.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(gpui::transparent_black())
                                    .when(focused, |s| s.border_color(rgb(t.text_3)))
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
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.from_open(!open, window, cx);
                                    })),
                            ),
                    )
                    // Select propagates the arrow that opens the list.
                    .on_action(|_: &SelectUp, _, cx| cx.stop_propagation())
                    .on_action(|_: &SelectDown, _, cx| cx.stop_propagation())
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
        if self.remote() || p.background.is_none() {
            return;
        }
        self.ctx = None;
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

    fn opacity_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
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
                    .relative()
                    .child(self.slider_el(crate::slider::Which::Opacity, true, cx))
                    .when(
                        stop_has_keys(OPACITY, window) && window.last_input_was_keyboard(),
                        |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .inset(px(-3.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(t.text_3)),
                            )
                        },
                    ),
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
            i18n::tr("opacity.body"),
        );
        Some(self.dialog(
            i18n::arg("opacity.title", "name", &project),
            vec![body, row.into_any_element()],
            i18n::tr("opacity.action").into(),
            false,
            cx,
        ))
    }

    // ---- The color picker ----

    /// `pickProjectColor`: the picker for a project's accent.
    pub fn open_color(&mut self, project: &str) {
        if self.remote() {
            return;
        }
        let Some(p) = self.projects.iter().find(|p| p.name == project) else {
            return;
        };
        let start = p.color.as_deref().and_then(hex_of).unwrap_or(DEFAULT_COLOR);
        self.ctx = None;
        self.input_put(HEX, &format!("#{start:06x}"));
        self.color = Some(ColorPick {
            title: i18n::arg("color.title", "name", &project),
            project: Some(project.to_owned()),
            hsv: to_hsv(start),
            error: None,
        });
    }

    /// Custom color… of Avatar…: the picker over that dialog, at the
    /// avatar's color. Set color saves it, and Avatar… stays open.
    pub(crate) fn open_avatar_color(&mut self, title: String, start: &str) {
        let start = hex_of(start).unwrap_or(DEFAULT_COLOR);
        self.input_put(HEX, &format!("#{start:06x}"));
        self.color = Some(ColorPick {
            title,
            project: None,
            hsv: to_hsv(start),
            error: None,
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
        // The avatar's color: the picker closes when the color is saved.
        let Some(project) = project else {
            return self.avatar_custom(hex, cx);
        };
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
            focus_color: t.text_3,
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
        let mut content = vec![
            area.into_any_element(),
            hue.into_any_element(),
            readout.into_any_element(),
        ];
        if let Some(e) = &c.error {
            content.push(self.dialog_error(e).into_any_element());
        }
        Some(self.dialog(
            c.title.clone(),
            content,
            i18n::tr("color.action").into(),
            false,
            cx,
        ))
    }
}

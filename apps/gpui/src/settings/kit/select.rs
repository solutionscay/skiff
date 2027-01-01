//! Base Select owns the combobox actions. Base 1.2 leaves the list and
//! option collection to the application.
use std::rc::Rc;

use gpui::{
    AccessibleAction, AnyElement, App, BoxShadow, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window,
    base::{
        A11yDisabledExt, Popup, Select,
        actions::{SelectDown, SelectUp},
    },
    div, phi, point,
    prelude::FluentBuilder,
    px, rgb, svg,
};

use crate::{
    Workspace, icons,
    settings::stops::Kind,
    theme::{BODY_SIZE, CONTROL_RADIUS, Tokens},
    tree::rgba_of,
};

pub(crate) struct SelectOption {
    pub key: String,
    pub value: String,
    pub label: String,
    pub selected: bool,
    pub disabled: bool,
    /// The agent glyph before the label, by kind.
    pub glyph: Option<&'static str>,
}

struct State {
    focus: FocusHandle,
    scroll: ScrollHandle,
    open: bool,
    active: Option<usize>,
}

#[derive(Clone)]
struct Picker {
    view: gpui::WeakEntity<Workspace>,
    id: SharedString,
    route: u64,
    options: Rc<[SelectOption]>,
    state: Entity<State>,
}

impl Picker {
    fn change(&self, open: bool, window: &mut Window, cx: &mut App) {
        if open {
            let ok = self
                .view
                .update(cx, |this, cx| {
                    if this.hosts.generation != self.route
                        || (self.id.starts_with("sched-pk:") && this.ledger.editor.making())
                    {
                        return false;
                    }
                    this.input_blur(window, cx);
                    if self.id.starts_with("sched-pk:") && this.settings.is_none() {
                        if !this.take_schedule_picker(&self.id) {
                            return false;
                        }
                    } else {
                        this.stop_take(&self.id);
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
        }
        self.state.update(cx, |s, cx| {
            if open {
                s.focus.focus(window, cx);
                s.active = self
                    .options
                    .iter()
                    .position(|o| o.selected && !o.disabled)
                    .or_else(|| self.options.iter().position(|o| !o.disabled));
                if let Some(i) = s.active {
                    s.scroll.scroll_to_item(i);
                }
            }
            s.open = open;
            cx.notify();
        });
    }

    fn step(&self, down: bool, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            let Some(at) = s.active else { return };
            let len = self.options.len();
            for n in 1..=len {
                let i = (at + if down { n } else { len - n }) % len;
                if !self.options[i].disabled {
                    s.active = Some(i);
                    s.scroll.scroll_to_item(i);
                    cx.notify();
                    break;
                }
            }
        });
    }

    fn choose(&self, index: usize, window: &mut Window, cx: &mut App) {
        let Some(option) = self.options.get(index).filter(|o| !o.disabled) else {
            return;
        };
        if !self.state.read(cx).open {
            return;
        }
        self.change(false, window, cx);
        self.state.read(cx).focus.clone().focus(window, cx);
        let _ = self.view.update(cx, |this, cx| {
            if this.hosts.generation == self.route {
                this.settings_pick(&option.key, &option.value, cx);
                cx.notify();
            }
        });
    }

    fn list(
        &self,
        title: SharedString,
        t: Tokens,
        pc: u32,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let state = self.state.read(cx);
        let scroll = &state.scroll;
        let pointer = window.mouse_position();
        let options = self.options.iter().enumerate().map(|(i, option)| {
            let active = state.active == Some(i);
            let hover = self.state.clone();
            let click = self.clone();
            let activate = self.clone();
            div()
                .id(("option", i))
                .role(Role::ListBoxOption)
                .aria_label(option.label.clone())
                .aria_selected(option.selected)
                .aria_position_in_set(i + 1)
                .aria_size_of_set(self.options.len())
                .h(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(16.))
                .text_size(px(BODY_SIZE))
                .text_color(rgb(if option.disabled { t.text_dim } else { t.text }))
                .when(active, |d| {
                    d.aria_active_descendant()
                        .bg(rgba_of(pc, 0.22))
                        .border_l_2()
                        .border_color(rgb(pc))
                        .pl(px(14.))
                })
                .when(!option.disabled, |d| {
                    d.cursor_pointer()
                        .on_mouse_move(move |e, _, cx| {
                            if pointer != e.position && hover.read(cx).active != Some(i) {
                                hover.update(cx, |s, cx| {
                                    s.active = Some(i);
                                    cx.notify();
                                });
                            }
                        })
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            click.choose(i, window, cx);
                        })
                        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                            activate.choose(i, window, cx)
                        })
                })
                .child(div().w(px(14.)).flex_none().when(option.selected, |d| {
                    d.child(
                        svg()
                            .path(icons::path("indicators-check"))
                            .size(px(14.))
                            .text_color(rgb(t.text_3)),
                    )
                }))
                .children(option.glyph.map(|kind| agent_glyph(t, kind)))
                .child(div().min_w_0().truncate().child(option.label.clone()))
                .a11y_disabled(option.disabled)
        });
        let dismiss = self.clone();
        div()
            .id("choices")
            .w(px(320.))
            .max_w(window.viewport_size().width)
            .flex()
            .flex_col()
            .rounded(px(8.))
            .overflow_hidden()
            .bg(rgb(t.bg_panel))
            .border_1()
            .border_color(rgb(t.rule_strong))
            .shadow(vec![BoxShadow {
                color: rgba_of(0, 0.5),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .on_mouse_down_out(move |_, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                dismiss.change(false, window, cx);
            })
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text_3))
                    .truncate()
                    .child(title.clone()),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("options")
                            .role(Role::ListBox)
                            .aria_label(title)
                            .max_h((window.viewport_size().height - px(50.)).max(px(40.)))
                            .flex()
                            .flex_col()
                            .track_scroll(scroll)
                            .overflow_y_scroll()
                            .children(options),
                    )
                    .children(
                        self.view
                            .upgrade()
                            .map(|v| v.read(cx).overlay_scrollbar(scroll)),
                    ),
            )
            .into_any_element()
    }
}

/// An agent's glyph in its color, at the size of a row's lead.
pub(crate) fn agent_glyph(t: Tokens, kind: &'static str) -> AnyElement {
    svg()
        .path(icons::path(kind))
        .size(px(14.))
        .flex_none()
        .text_color(rgb(t.ink(icons::agent_color(kind))))
        .into_any_element()
}

#[derive(IntoElement)]
struct Trigger {
    view: gpui::WeakEntity<Workspace>,
    id: SharedString,
    route: u64,
    label: SharedString,
    value: SharedString,
    options: Vec<SelectOption>,
    face: AnyElement,
    mark: Option<AnyElement>,
    handle: Option<FocusHandle>,
    fill: bool,
    tokens: Tokens,
    pc: u32,
}

impl RenderOnce for Trigger {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fill = self.fill;
        let enabled = !self.options.is_empty();
        let state = window.use_keyed_state(
            SharedString::from(format!("select:{}:{}:{}", self.route, self.id, enabled)),
            cx,
            |_, cx| State {
                focus: self.handle.clone().unwrap_or_else(|| cx.focus_handle()),
                open: false,
                active: None,
                scroll: ScrollHandle::new(),
            },
        );
        let picker = Picker {
            view: self.view,
            id: self.id.clone(),
            route: self.route,
            options: self.options.into(),
            state,
        };
        let focus = picker.state.read(cx).focus.clone();
        // A field, another stop or a dialog can take focus without a click.
        if picker.state.read(cx).open && !focus.is_focused(window) {
            picker.change(false, window, cx);
        }
        let open = picker.state.read(cx).open;
        let dismiss = picker.clone();
        let tab = picker.clone();
        let back = picker.clone();
        let change = picker.clone();
        let click = picker.clone();
        let confirm = picker.clone();
        let up = picker.clone();
        let trigger = div()
            .id("trigger")
            .relative()
            .flex()
            .items_center()
            .when(fill, |d| d.size_full())
            .when(enabled, |d| {
                d.cursor_pointer().on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    click.change(!open, window, cx);
                })
            })
            .children(self.mark)
            .child(self.face);
        let popup = Popup::new("popup", trigger)
            .when(fill, |p| p.size_full())
            .when(open, |p| {
                p.content(picker.list(self.label.clone(), self.tokens, self.pc, window, cx))
            });
        // The active descendant shares the stop's focus. Settings synchronizes
        // the window to this handle on each frame.
        let select = Select::new(self.id)
            .line_height(phi())
            .when(fill, |d| d.size_full())
            .focus_handle(&focus)
            .content_focus_handle(&focus)
            .disabled(!enabled)
            .open(open)
            .accessibility_label(self.label)
            .accessibility_value(self.value)
            .on_open_change(move |open, window, cx| {
                if open {
                    change.change(true, window, cx);
                }
            })
            .on_dismiss(move |window, cx| dismiss.change(false, window, cx))
            .on_confirm(move |window, cx| {
                let active = confirm.state.read(cx).active;
                if let Some(i) = active {
                    confirm.choose(i, window, cx);
                }
            })
            .child(popup);
        // Select propagates the opening arrow. Consume it before Settings
        // moves the stop, and move through choices only on subsequent arrows.
        div()
            .when(fill, |d| d.size_full())
            .when(!fill, |d| d.flex_none().max_w_full())
            .on_action(move |_: &SelectUp, _, cx| {
                if open {
                    up.step(false, cx);
                }
            })
            .on_action(move |_: &SelectDown, _, cx| {
                if open {
                    picker.step(true, cx);
                }
            })
            .when(open, |d| {
                d.on_action(move |_: &crate::input::TabKey, window, cx| {
                    tab.change(false, window, cx);
                    cx.propagate();
                })
                .on_action(move |_: &crate::input::TabBackKey, window, cx| {
                    back.change(false, window, cx);
                    cx.propagate();
                })
                .on_key_down(|_, _, cx| cx.stop_propagation())
            })
            .child(select)
    }
}

impl Workspace {
    /// Fill a Settings cell or fit the inline face to a schedule sentence.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn select_picker(
        &self,
        id: String,
        label: &str,
        shown: &str,
        options: Vec<SelectOption>,
        face: AnyElement,
        fill: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (mark, handle) = if options.is_empty() {
            (None, None)
        } else {
            let inset = if fill { 4. } else { 0. };
            let (mark, handle) = self.stop_made(&id, Kind::Press, inset, CONTROL_RADIUS, cx);
            (
                Some(mark),
                handle.or_else(|| self.schedule_picker_handle(&id, cx)),
            )
        };
        Trigger {
            view: cx.weak_entity(),
            id: id.into(),
            route: self.hosts.generation,
            label: label.to_owned().into(),
            value: shown.to_owned().into(),
            options,
            face,
            mark,
            handle,
            fill,
            tokens: self.tokens,
            pc: self.project_color(None),
        }
        .into_any_element()
    }
}
